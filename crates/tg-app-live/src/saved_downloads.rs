//! The list of downloads over a restart.
//!
//! Port of `DownloadManager::serializator`, `deserialize` and the file check of `resolve`
//! (`data/data_download_manager.cpp`). The bytes are those Telegram Desktop keeps in the
//! `lskLocations` file of the account.

use std::path::Path;

use tg_app_core::info::backend::{DownloadEntry, DownloadStatus};
use tg_data::PeerId as DataPeerId;
use tg_storage::{DataStreamError, QDataStreamReader, QDataStreamWriter};

use crate::admin::with_admin_state;
use crate::convert::{from_data_peer, to_data_peer};
use crate::session::LiveSession;

/// `kMaxFileSize`.
const MAX_FILE_SIZE: u32 = 4000 * 1024 * 1024;
const MAX_COUNT: i32 = 99_999;
/// `DownloadType`.
const DOCUMENT: i32 = 0;
const PHOTO: i32 = 1;

/// What is saved of a download besides its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DownloadSource {
    pub object_id: u64,
    pub is_photo: bool,
    pub peer_access_hash: u64,
    /// Milliseconds.
    pub started: i64,
}

/// `DownloadedId`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Saved {
    source: DownloadSource,
    size: u32,
    peer: DataPeerId,
    msg: i64,
    path: String,
}

fn write(list: &[Saved]) -> Vec<u8> {
    let mut w = QDataStreamWriter::new();
    w.write_i32(i32::try_from(list.len()).unwrap_or(i32::MAX));
    for saved in list {
        w.write_u64(saved.source.object_id);
        w.write_i32(if saved.source.is_photo {
            PHOTO
        } else {
            DOCUMENT
        });
        w.write_i64(saved.source.started);
        w.write_u32(saved.size);
        w.write_u64(saved.peer.raw());
        w.write_i64(saved.msg);
        w.write_u64(saved.source.peer_access_hash);
        w.write_qstring(&saved.path);
    }
    w.into_bytes()
}

/// Nothing when anything in it is wrong, like Telegram Desktop.
fn read(bytes: &[u8]) -> Vec<Saved> {
    fn all(bytes: &[u8]) -> Result<Option<Vec<Saved>>, DataStreamError> {
        let mut r = QDataStreamReader::new(bytes);
        let count = r.read_i32()?;
        if count <= 0 || count > MAX_COUNT {
            return Ok(None);
        }
        let mut list = Vec::new();
        for _ in 0..count {
            let object_id = r.read_u64()?;
            let kind = r.read_i32()?;
            let started = r.read_i64()?;
            let size = r.read_u32()?;
            let peer = DataPeerId::from_raw(r.read_u64()?);
            let msg = r.read_i64()?;
            let peer_access_hash = r.read_u64()?;
            let path = r.read_qstring()?;
            if path.is_empty()
                || size == 0
                || size > MAX_FILE_SIZE
                || !(DOCUMENT..=PHOTO).contains(&kind)
            {
                return Ok(None);
            }
            list.push(Saved {
                source: DownloadSource {
                    object_id,
                    is_photo: kind == PHOTO,
                    peer_access_hash,
                    started,
                },
                size,
                peer,
                msg,
                path,
            });
        }
        Ok(Some(list))
    }
    if bytes.is_empty() {
        return Vec::new();
    }
    match all(bytes) {
        Ok(Some(list)) => list,
        Ok(None) => Vec::new(),
        Err(err) => {
            tracing::warn!(%err, "the saved list of downloads is not readable");
            Vec::new()
        }
    }
}

fn is_there(saved: &Saved) -> bool {
    std::fs::metadata(&saved.path).is_ok_and(|m| m.is_file() && m.len() == u64::from(saved.size))
}

impl LiveSession {
    /// Puts the saved downloads into the list. Those whose file is gone or changed are left out;
    /// a thread asks the disk.
    pub fn load_downloads(&self, bytes: &[u8]) {
        let saved = read(bytes);
        if saved.is_empty() {
            return;
        }
        with_admin_state(self, |st| st.downloads_loading = true);
        let live = self.clone();
        let spawned = std::thread::Builder::new()
            .name("saved downloads".to_owned())
            .spawn(move || {
                let count = saved.len();
                let there: Vec<_> = saved.into_iter().filter(is_there).collect();
                live.add_saved_downloads(&there, there.len() != count);
            });
        if let Err(err) = spawned {
            // The saved list stays as it is.
            tracing::warn!("the list of downloads is not loaded: {err}");
        }
    }

    fn add_saved_downloads(&self, saved: &[Saved], some_left_out: bool) {
        with_admin_state(self, |st| {
            // The newest is saved last and shown first.
            for saved in saved.iter().rev() {
                st.next_download_id += 1;
                let id = st.next_download_id;
                st.download_sources.insert(id, saved.source);
                let name = Path::new(&saved.path).file_name().unwrap_or_default();
                st.downloads.push(DownloadEntry {
                    id,
                    peer_id: from_data_peer(saved.peer),
                    peer_title: String::new(),
                    msg_id: i32::try_from(saved.msg).unwrap_or(0),
                    file_name: name.to_string_lossy().into_owned(),
                    mime_type: String::new(),
                    total_bytes: u64::from(saved.size),
                    local_path: Some(saved.path.clone()),
                    started_at: i32::try_from(saved.source.started / 1000).unwrap_or(0),
                    date_group: String::new(),
                    status: DownloadStatus::Completed,
                });
            }
            st.downloads_loading = false;
            st.downloads_changed |= some_left_out;
        });
        self.bridge_state().notify_ui();
    }

    /// The finished downloads as they are saved, if they changed since the last call.
    pub fn take_changed_downloads(&self) -> Option<Vec<u8>> {
        with_admin_state(self, |st| {
            if st.downloads_loading || !std::mem::take(&mut st.downloads_changed) {
                return None;
            }
            let saved: Vec<Saved> = st
                .downloads
                .iter()
                .rev()
                .filter(|entry| matches!(entry.status, DownloadStatus::Completed))
                .filter_map(|entry| {
                    let size = u32::try_from(entry.total_bytes).ok()?;
                    (1..=MAX_FILE_SIZE).contains(&size).then_some(())?;
                    Some(Saved {
                        source: *st.download_sources.get(&entry.id)?,
                        size,
                        peer: to_data_peer(entry.peer_id),
                        msg: i64::from(entry.msg_id),
                        path: entry.local_path.clone()?,
                    })
                })
                .collect();
            Some(if saved.is_empty() {
                Vec::new()
            } else {
                write(&saved)
            })
        })
    }

    /// Remembers what a row of the list loads.
    pub(crate) fn note_download_source(&self, download: u64, source: DownloadSource) {
        with_admin_state(self, |st| {
            st.download_sources.insert(download, source);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(path: &str) -> Saved {
        Saved {
            source: DownloadSource {
                object_id: 0x0102_0304_0506_0708,
                is_photo: false,
                peer_access_hash: 9,
                started: 1_750_000_000_001,
            },
            size: 5,
            peer: DataPeerId::from_raw(0x0002_0000_0000_0007),
            msg: 33,
            path: path.to_owned(),
        }
    }

    /// The field order and widths of `DownloadManager::serializator`.
    #[test]
    fn the_bytes_are_those_of_telegram_desktop() {
        let bytes = write(&[saved("ab")]);
        let mut expected = Vec::new();
        expected.extend(1_i32.to_be_bytes());
        expected.extend(0x0102_0304_0506_0708_u64.to_be_bytes());
        expected.extend(0_i32.to_be_bytes());
        expected.extend(1_750_000_000_001_i64.to_be_bytes());
        expected.extend(5_u32.to_be_bytes());
        expected.extend(0x0002_0000_0000_0007_u64.to_be_bytes());
        expected.extend(33_i64.to_be_bytes());
        expected.extend(9_u64.to_be_bytes());
        expected.extend([0, 0, 0, 4, 0, b'a', 0, b'b']);
        assert_eq!(bytes, expected);
        assert_eq!(read(&bytes), [saved("ab")]);
    }

    #[test]
    fn a_broken_list_is_an_empty_one() {
        let bytes = write(&[saved("ab"), saved("cd")]);
        assert_eq!(read(&bytes[..bytes.len() - 1]), []);
        assert_eq!(read(&write(&[saved("ab"), saved("")])), []);
        assert_eq!(read(&[]), []);
    }
}
