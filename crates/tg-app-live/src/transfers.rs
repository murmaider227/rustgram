//! Files that are saved, opened or uploaded in the background.
//!
//! Port origin: `data/data_download_manager.cpp` (a file loads while the window goes on, can be
//! cancelled, and is written part by part to the path it was asked for) and `Api::PeerPhoto`
//! (`api/api_peer_photo.cpp`). Unlike tdesktop's loaders on the session thread, each transfer has a
//! thread of its own that waits for the network and the disk.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tg_app_core::core_types::dto::contacts_extras::ContactProfilePhotoUpload;
use tg_app_core::info::backend::{DownloadEntry, DownloadStatus, InfoBackend};
use tg_app_core::media::backend::{MediaBackend, MediaRef};
use tg_app_core::media::transfers::{
    FileTarget, FinishedTransfer, Transfer, TransferError, TransferKind,
};
use tg_app_core::settings::backend::ProfilePhotoUpload;
use tg_app_core::stand_in::types::PeerId;
use tg_media::transfer::download::CancelToken;
use tg_media::transfer::{DOWNLOAD_PART_SIZE, FileOrigin};
use tg_tl::enums as tl_enums;

use crate::convert::now_unix_i32;
use crate::media::{ResolvedMediaLocation, block_on_runtime, download_part_with_cdn_and_refresh};
use crate::media_cache::MAX_INLINE_AUTO_DOWNLOAD_BYTES;
use crate::saved_downloads::DownloadSource;
use crate::session::{LiveSession, blob_key, is_whole, mark_downloaded_file_zone_identifier};

/// A photo to upload.
#[derive(Debug, Clone)]
pub(crate) enum PhotoJob {
    /// Of your profile, a bot of yours, a group or a channel (JPEG).
    Peer(PeerId, Vec<u8>),
    /// For a contact, or suggested to one.
    Contact(PeerId, ContactProfilePhotoUpload),
    /// Of your profile, a picture or a video.
    Profile(ProfilePhotoUpload),
}

#[derive(Debug)]
struct Running {
    view: Transfer,
    /// Its row in the list of downloads.
    download: Option<u64>,
    cancel: CancelToken,
}

/// A file that is there and waits to be opened by the window's thread.
#[derive(Debug)]
struct ToOpen {
    item: MediaRef,
    path: PathBuf,
    confirmed: bool,
}

#[derive(Debug)]
enum Ended {
    Finished(FinishedTransfer),
    Open(ToOpen),
}

#[derive(Debug, Default)]
struct State {
    last_id: u64,
    running: Vec<Running>,
    ended: Vec<Ended>,
    /// What each row of the list of downloads loads, to start it again.
    sources: HashMap<u64, (MediaRef, FileTarget)>,
}

/// The transfers of one session, shared by its handles.
#[derive(Debug, Clone, Default)]
pub(crate) struct Transfers(Arc<Mutex<State>>);

/// What the thread of one transfer reports to.
#[derive(Clone)]
pub(crate) struct Watch {
    id: u64,
    cancel: CancelToken,
    transfers: Transfers,
    bridge: Arc<crate::bridge::LiveBridgeState>,
}

/// The text of a transfer that was cancelled; nobody sees it.
const CANCELLED: &str = "cancelled";

impl Watch {
    /// Tells how far the transfer is; an error when it was cancelled.
    pub(crate) fn step(&self, done: u64, total: u64) -> Result<(), String> {
        if self.cancel.is_cancelled() {
            return Err(CANCELLED.to_owned());
        }
        if let Some(job) = self
            .transfers
            .lock()
            .running
            .iter_mut()
            .find(|j| j.view.id == self.id)
        {
            job.view.done = done;
            job.view.total = total;
        }
        self.bridge.notify_ui();
        Ok(())
    }

    /// Whether the end counts: `false` for a cancelled transfer.
    fn end(&self, ended: Ended) -> bool {
        let mut state = self.transfers.lock();
        let before = state.running.len();
        state.running.retain(|job| job.view.id != self.id);
        let counts = state.running.len() != before;
        if counts {
            state.ended.push(ended);
        }
        drop(state);
        self.bridge.notify_ui();
        counts
    }
}

impl Transfers {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn begin(
        &self,
        live: &LiveSession,
        name: String,
        kind: TransferKind,
        total: u64,
        download: Option<u64>,
    ) -> Watch {
        let cancel = CancelToken::new();
        let mut state = self.lock();
        state.last_id += 1;
        let id = state.last_id;
        state.running.push(Running {
            view: Transfer {
                id,
                name,
                kind,
                done: 0,
                total,
            },
            download,
            cancel: cancel.clone(),
        });
        drop(state);
        Watch {
            id,
            cancel,
            transfers: self.clone(),
            bridge: Arc::clone(live.bridge_state()),
        }
    }

    pub(crate) fn running(&self) -> Vec<Transfer> {
        self.lock()
            .running
            .iter()
            .map(|job| job.view.clone())
            .collect()
    }

    /// The downloads of the files of messages: number, message, how far.
    pub(crate) fn of_messages(&self) -> Vec<(u64, MediaRef, u64, u64)> {
        let state = self.lock();
        let files = state.running.iter().filter_map(|job| match job.view.kind {
            TransferKind::File { item, .. } => {
                Some((job.view.id, item, job.view.done, job.view.total))
            }
            TransferKind::Photo { .. } => None,
        });
        files.collect()
    }

    /// Stops a transfer; its row in the list of downloads, if it has one.
    fn cancel(&self, id: u64) -> Option<u64> {
        let mut state = self.lock();
        let at = state.running.iter().position(|job| job.view.id == id)?;
        let job = state.running.remove(at);
        job.cancel.cancel();
        job.download
    }

    /// How far the download of a row in the list is, while it runs.
    pub(crate) fn download_progress(&self, download: u64) -> Option<(u64, u64)> {
        self.lock()
            .running
            .iter()
            .find(|job| job.download == Some(download))
            .map(|job| (job.view.done, job.view.total))
    }

    /// Stops the download of a row that leaves the list.
    pub(crate) fn forget_download(&self, download: u64) {
        let mut state = self.lock();
        state.sources.remove(&download);
        state.running.retain(|job| {
            let stays = job.download != Some(download);
            if !stays {
                job.cancel.cancel();
            }
            stays
        });
    }

    /// Stops everything: the account goes away.
    pub(crate) fn cancel_all(&self) {
        let mut state = self.lock();
        for job in state.running.drain(..) {
            job.cancel.cancel();
        }
        state.ended.clear();
        state.sources.clear();
    }

    pub(crate) fn take_finished(&self) -> Vec<FinishedTransfer> {
        let ended = std::mem::take(&mut self.lock().ended);
        ended
            .into_iter()
            .map(|ended| match ended {
                Ended::Finished(finished) => finished,
                Ended::Open(file) => FinishedTransfer {
                    result: open(&file).map(|()| Some(file.path)),
                    kind: TransferKind::File {
                        item: file.item,
                        target: FileTarget::Open {
                            confirmed: file.confirmed,
                        },
                    },
                },
            })
            .collect()
    }
}

fn open(file: &ToOpen) -> Result<(), TransferError> {
    if file.confirmed {
        crate::media::launch_external_file_confirmed(&file.path)
    } else {
        crate::media::launch_external_file(&file.path)
    }
    .map_err(|err| TransferError::Refused(format!("{err:#}")))
}

/// The file being written: removed again unless [`Self::keep`] is called.
struct PartFile {
    path: PathBuf,
    kept: bool,
}

impl PartFile {
    fn keep(mut self) -> PathBuf {
        self.kept = true;
        std::mem::take(&mut self.path)
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        if !self.kept {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl LiveSession {
    /// `PeerAccessHash` of the download manager.
    fn peer_access_hash(&self, peer: tg_data::PeerId) -> u64 {
        self.read_session(|session| match session.peer(peer) {
            Some(tg_data::Peer::User(user)) => user.access_hash,
            Some(tg_data::Peer::Channel(channel)) => channel.access_hash,
            _ => 0,
        })
    }

    /// The size a finished file has on the disk: it is recognized by it after a restart.
    fn note_file_size(&self, download: u64, path: &Path) {
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        crate::admin::with_admin_state(self, |st| {
            if let Some(entry) = st.downloads.iter_mut().find(|d| d.id == download) {
                entry.total_bytes = meta.len();
            }
        });
    }

    /// Stops all background transfers of this account.
    pub fn cancel_transfers(&self) {
        self.transfers.cancel_all();
    }

    /// Stops a transfer and takes its row out of the list of downloads.
    pub(crate) fn cancel_transfer_live(&self, id: u64) {
        if let Some(download) = self.transfers.cancel(id) {
            self.transfers.forget_download(download);
            self.forget_download_entry(download);
        }
    }

    /// A new try takes the place of the row that says "Failed".
    fn forget_failed_download(&self, item: MediaRef, target: &FileTarget) {
        let mut state = self.transfers.lock();
        let state = &mut *state;
        let running = &state.running;
        let mut failed = Vec::new();
        state.sources.retain(|&download, source| {
            let replaced = source.0 == item
                && source.1 == *target
                && !running.iter().any(|job| job.download == Some(download));
            if replaced {
                failed.push(download);
            }
            !replaced
        });
        for download in failed {
            self.forget_download_entry(download);
        }
    }

    /// Starts a download of the list again (`Retry`); `false` when nothing is known of it.
    pub(crate) fn restart_download(&self, download: u64) -> Result<bool, String> {
        let source = self.transfers.lock().sources.get(&download).cloned();
        let Some((item, target)) = source else {
            return Ok(false);
        };
        if let Some(FinishedTransfer {
            result: Err(err), ..
        }) = self.start_file_transfer_live(item, target)
        {
            tracing::warn!("a download did not start again: {err:?}");
            return Err(tg_lang::tr::lng_attach_failed());
        }
        Ok(true)
    }

    /// Downloads the file of `item` in the background. `Some` when it cannot start.
    pub(crate) fn start_file_transfer_live(
        &self,
        item: MediaRef,
        target: FileTarget,
    ) -> Option<FinishedTransfer> {
        let kind = TransferKind::File {
            item,
            target: target.clone(),
        };
        let refused = |err: anyhow::Error| {
            Some(FinishedTransfer {
                kind: kind.clone(),
                result: Err(TransferError::Refused(format!("{err:#}"))),
            })
        };
        if let Err(err) = self.refuse_timed_media(item) {
            return refused(err);
        }
        let Some((shown, (peer, msg, resolved))) =
            self.get_item(item).zip(self.resolve_media_by_id(item.id))
        else {
            return refused(anyhow::anyhow!("media item {} not found", item.id.0));
        };
        let name = if shown.file_name.is_empty() {
            format!("rustgram_media_{}", item.id.0)
        } else {
            shown.file_name
        };
        let destination = match &target {
            FileTarget::Save(path) | FileTarget::Replace(path) => path.clone(),
            FileTarget::Open { .. } => match self.require_external_open_temp_dir() {
                Ok(dir) => dir.join(tg_platform::file_safety::sanitize_filename(&name)),
                Err(err) => return refused(err),
            },
        };
        self.forget_failed_download(item, &target);
        let download = self.track_download(DownloadEntry {
            id: 0,
            peer_id: PeerId(shown.peer_id),
            peer_title: self
                .peer_profile(PeerId(shown.peer_id))
                .map(|peer| peer.title)
                .unwrap_or_default(),
            msg_id: shown.msg_id,
            file_name: name.clone(),
            mime_type: shown.mime_type,
            total_bytes: resolved.size,
            local_path: None,
            started_at: now_unix_i32(),
            date_group: String::new(),
            status: DownloadStatus::Downloading {
                received_bytes: 0,
                total_bytes: resolved.size,
            },
        });
        let is_photo = matches!(
            resolved.location,
            tl_enums::InputFileLocation::InputPhotoFileLocation(_)
        );
        self.note_download_source(
            download,
            DownloadSource {
                object_id: item.id.0,
                is_photo,
                peer_access_hash: self.peer_access_hash(peer),
                started: i64::from(now_unix_i32()) * 1000,
            },
        );
        self.transfers
            .lock()
            .sources
            .insert(download, (item, target.clone()));
        let watch = self
            .transfers
            .begin(self, name, kind.clone(), resolved.size, Some(download));
        let origin = FileOrigin {
            peer_id: Some(peer.0),
            msg_id: (msg.0 != 0).then_some(msg.0 as i32),
            sticker_set_id: None,
        };
        let live = self.clone();
        let run = watch.clone();
        let done_kind = kind.clone();
        let spawned = std::thread::Builder::new()
            .name("file transfer".to_owned())
            .spawn(move || {
                let replaces = matches!(target, FileTarget::Replace(_));
                let saved = live.download_to(&destination, replaces, resolved, &origin, &run);
                let (status, path) = match &saved {
                    Ok(path) => {
                        live.transfers.lock().sources.remove(&download);
                        live.note_file_size(download, path);
                        (DownloadStatus::Completed, Some(path.display().to_string()))
                    }
                    Err(err) => {
                        tracing::warn!("a download ended early: {err:?}");
                        let reason = tg_lang::tr::lng_attach_failed();
                        (DownloadStatus::Failed { reason }, None)
                    }
                };
                live.update_download_status(download, status, path);
                drop(live);
                let ended = match (saved, target) {
                    (Ok(path), FileTarget::Open { confirmed }) => Ended::Open(ToOpen {
                        item,
                        path,
                        confirmed,
                    }),
                    (saved, _) => Ended::Finished(FinishedTransfer {
                        kind: done_kind,
                        result: saved.map(Some),
                    }),
                };
                run.end(ended);
            });
        if let Err(err) = spawned {
            self.cancel_transfer_live(watch.id);
            return refused(err.into());
        }
        None
    }

    /// Writes the file at `resolved` to a free name at `destination`, part by part. With `replaces`
    /// the complete file then takes the place of the one at `destination`.
    fn download_to(
        &self,
        destination: &Path,
        replaces: bool,
        resolved: ResolvedMediaLocation,
        origin: &FileOrigin,
        watch: &Watch,
    ) -> Result<PathBuf, TransferError> {
        let broken = TransferError::Broken;
        let (key, tag) = blob_key(&resolved);
        let cached = key
            .as_ref()
            .and_then(|key| self.media_cache().get_blob(key))
            .filter(|bytes| is_whole(&resolved, bytes));
        // Takes the name first, as tdesktop's loader does: two downloads never write to one file.
        let first = cached.as_deref().unwrap_or_default();
        let path = tg_platform::file_safety::write_unique_file_at_destination(destination, first)
            .map_err(|err| TransferError::NotWritten(err.to_string()))?;
        let file = PartFile { path, kept: false };
        if let Some(bytes) = &cached {
            let size = bytes.len() as u64;
            watch.step(size, size).map_err(broken)?;
        } else {
            let bytes = self
                .download_parts(&file.path, resolved, origin, watch)
                .map_err(broken)?;
            if let (Some(key), Some(bytes)) = (key, bytes) {
                let _ = self.media_cache().put_blob(&key, tag, &bytes);
            }
        }
        mark_downloaded_file_zone_identifier(&file.path);
        // A cancel that came with the last part still counts.
        if watch.cancel.is_cancelled() {
            return Err(broken(CANCELLED.to_owned()));
        }
        if replaces {
            std::fs::rename(&file.path, destination)
                .map_err(|err| TransferError::NotWritten(err.to_string()))?;
            file.keep();
            return Ok(destination.to_path_buf());
        }
        Ok(file.keep())
    }

    /// Returns the bytes too when the file is small enough for the media cache.
    fn download_parts(
        &self,
        path: &Path,
        resolved: ResolvedMediaLocation,
        origin: &FileOrigin,
        watch: &Watch,
    ) -> Result<Option<Vec<u8>>, String> {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(|err| err.to_string())?;
        let rpc = self.runtime().rpc();
        let session = self.runtime().session();
        let dc_id = if resolved.dc_id > 0 {
            resolved.dc_id
        } else {
            tg_api::RpcClient::main_dc_id(rpc)
        };
        let total = resolved.size;
        let mut location = resolved.location;
        let mut kept = (total > 0 && total <= MAX_INLINE_AUTO_DOWNLOAD_BYTES).then(Vec::new);
        let mut cdn = None;
        let mut cdn_allowed = true;
        let mut done = 0u64;
        watch.step(0, total)?;
        loop {
            let mut part = block_on_runtime(
                self.runtime().tokio_handle(),
                download_part_with_cdn_and_refresh(
                    rpc,
                    dc_id,
                    &mut location,
                    done,
                    DOWNLOAD_PART_SIZE,
                    &mut cdn,
                    &mut cdn_allowed,
                    Some((session, origin)),
                ),
            )
            .map_err(|err| format!("{err:#}"))?;
            let last = part.len() < DOWNLOAD_PART_SIZE as usize;
            if total > 0 {
                part.truncate(usize::try_from(total - done).unwrap_or(usize::MAX));
            }
            file.write_all(&part).map_err(|err| err.to_string())?;
            if let Some(kept) = &mut kept {
                kept.extend_from_slice(&part);
            }
            done += part.len() as u64;
            watch.step(done, total.max(done))?;
            if total > 0 && done >= total {
                break;
            }
            if last {
                if done < total
                    && matches!(
                        location,
                        tl_enums::InputFileLocation::InputDocumentFileLocation(_)
                    )
                {
                    return Err(format!("the file ended after {done} of {total} bytes"));
                }
                break;
            }
        }
        file.flush().map_err(|err| err.to_string())?;
        Ok(kept)
    }

    /// Uploads and sets a photo in the background; `done_text` is told when it is there.
    pub(crate) fn start_photo(&self, job: PhotoJob, done_text: &str) {
        let kind = TransferKind::Photo {
            done_text: done_text.to_owned(),
        };
        let name = tg_lang::tr::lng_attach_photo();
        let watch = self.transfers.begin(self, name, kind.clone(), 0, None);
        let mut live = self.clone();
        live.upload_watch = Some(watch.clone());
        let id = watch.id;
        let spawned = std::thread::Builder::new()
            .name("photo upload".to_owned())
            .spawn(move || {
                let result = match job {
                    PhotoJob::Peer(peer, jpeg) => {
                        crate::settings_sync::set_peer_photo(&mut live, peer, jpeg)
                    }
                    PhotoJob::Contact(peer, request) => {
                        crate::contacts_extras::upload_contact_profile_photo(
                            &mut live, peer, request,
                        )
                        .map(|_| ())
                    }
                    PhotoJob::Profile(request) => {
                        crate::settings_sync::upload_profile_photo_live(&mut live, request)
                            .map(|_| ())
                    }
                };
                drop(live);
                watch.end(Ended::Finished(FinishedTransfer {
                    kind,
                    result: result.map(|()| None).map_err(TransferError::Broken),
                }));
            });
        if let Err(err) = spawned {
            self.transfers.cancel(id);
            tracing::warn!("photo upload not started: {err}");
        }
    }
}
