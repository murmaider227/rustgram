//! Where the bytes of an upload come from: memory, or a file that is read piece by piece.
//!
//! `Uploader` keeps `FilePrepareResult::filepath` and reads one part at a time
//! (`Entry::docFile`, `storage/file_upload.cpp`), so a large video never is in memory as a whole.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// Bytes to upload. Cloning is cheap.
#[derive(Debug, Clone)]
pub struct FileSource(Inner);

#[derive(Debug, Clone)]
enum Inner {
    Memory(Arc<Vec<u8>>),
    File(Arc<LocalFile>),
}

#[derive(Debug)]
struct LocalFile {
    path: PathBuf,
    size: u64,
    /// Opened with the first read, which is never on the UI thread.
    file: Mutex<Option<File>>,
    /// The app made this file: it goes when the last user of the source is gone.
    temporary: bool,
}

impl Drop for LocalFile {
    fn drop(&mut self) {
        if self.temporary {
            // Closed first: Windows does not delete an open file.
            *self.file.get_mut().unwrap_or_else(PoisonError::into_inner) = None;
            if let Err(err) = std::fs::remove_file(&self.path) {
                tracing::warn!(error = %err, "a converted video was not deleted");
            }
        }
    }
}

impl From<Vec<u8>> for FileSource {
    fn from(bytes: Vec<u8>) -> Self {
        Self(Inner::Memory(Arc::new(bytes)))
    }
}

impl From<Arc<Vec<u8>>> for FileSource {
    fn from(bytes: Arc<Vec<u8>>) -> Self {
        Self(Inner::Memory(bytes))
    }
}

impl FileSource {
    /// The file at `path`. Only its size is looked up here.
    pub fn file(path: &Path) -> std::io::Result<Self> {
        Self::local(path, false)
    }

    /// A file the app made for this upload; it is deleted with the source.
    pub(super) fn temporary_file(path: &Path) -> std::io::Result<Self> {
        Self::local(path, true)
    }

    fn local(path: &Path, temporary: bool) -> std::io::Result<Self> {
        Ok(Self(Inner::File(Arc::new(LocalFile {
            path: path.to_path_buf(),
            size: std::fs::metadata(path)?.len(),
            file: Mutex::new(None),
            temporary,
        }))))
    }

    /// Size in bytes.
    #[must_use]
    pub fn size(&self) -> u64 {
        match &self.0 {
            Inner::Memory(bytes) => bytes.len() as u64,
            Inner::File(file) => file.size,
        }
    }

    /// `length` bytes from `offset`. Blocks on the disk.
    pub(crate) fn read_blocking(&self, offset: u64, length: usize) -> std::io::Result<Vec<u8>> {
        let local = match &self.0 {
            Inner::Memory(bytes) => {
                let start = usize::try_from(offset).unwrap_or(usize::MAX);
                return start
                    .checked_add(length)
                    .and_then(|end| bytes.get(start..end))
                    .map(<[u8]>::to_vec)
                    .ok_or_else(|| std::io::ErrorKind::UnexpectedEof.into());
            }
            Inner::File(local) => local,
        };
        let mut guard = local.file.lock().unwrap_or_else(PoisonError::into_inner);
        let file = match &mut *guard {
            Some(file) => file,
            closed => closed.insert(File::open(&local.path)?),
        };
        // The number of parts is fixed already: half of an old and half of a new file is no file.
        if file.metadata()?.len() != local.size {
            return Err(std::io::Error::other("the file has changed"));
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut piece = vec![0; length];
        file.read_exact(&mut piece)?;
        Ok(piece)
    }

    /// Length and names of a song; `None` if it cannot be read as one. Blocks on the disk.
    pub(super) fn tags(&self) -> Option<tg_audio::AudioAttributes> {
        let (reader, hint_ext): (Box<dyn tg_audio::ReadSeek>, _) = match &self.0 {
            Inner::Memory(bytes) => (Box::new(std::io::Cursor::new(bytes.to_vec())), None),
            Inner::File(local) => {
                let ext = local.path.extension().and_then(|ext| ext.to_str());
                let file = File::open(&local.path).ok()?;
                (Box::new(file), ext.map(str::to_ascii_lowercase))
            }
        };
        let input = tg_audio::AudioInput {
            reader,
            byte_len: Some(self.size()),
            hint_ext,
        };
        let decoder = tg_audio::AudioDecoder::open(input).ok()?;
        Some(decoder.attributes().clone())
    }

    /// `length` bytes from `offset`, without blocking the runtime on the disk.
    pub(super) async fn read(&self, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        let read = match &self.0 {
            Inner::Memory(_) => self.read_blocking(offset, length),
            Inner::File(_) => {
                let source = self.clone();
                tokio::task::spawn_blocking(move || source.read_blocking(offset, length))
                    .await
                    .map_err(|err| format!("the file could not be read: {err}"))?
            }
        };
        read.map_err(|err| format!("the file could not be read: {err}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_in_pieces_and_a_temporary_one_is_deleted_at_the_end() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("made.mp4");
        std::fs::write(&path, b"0123456789").expect("write");
        let source = FileSource::temporary_file(&path).expect("source");
        assert_eq!(source.size(), 10);
        assert_eq!(source.read_blocking(4, 3).expect("piece"), b"456");
        assert!(source.read_blocking(8, 3).is_err());
        let second = source.clone();
        drop(source);
        assert!(path.exists(), "still in use");
        drop(second);
        assert!(!path.exists());
    }

    #[test]
    fn a_file_that_changes_during_the_upload_fails_it() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("own.mp4");
        std::fs::write(&path, b"0123456789").expect("write");
        let source = FileSource::file(&path).expect("source");
        assert_eq!(source.read_blocking(0, 4).expect("piece"), b"0123");
        std::fs::write(&path, b"another, longer text").expect("write");
        assert!(source.read_blocking(4, 4).is_err());
        drop(source);
        assert!(path.exists(), "the user's file stays");
    }
}
