//! Files that are saved, opened or uploaded while the window goes on (`Data::DownloadManager`,
//! `Api::PeerPhoto`): what is asked for, what runs and how it ended.

use std::path::{Path, PathBuf};

use super::backend::MediaRef;

/// What a downloaded file is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileTarget {
    /// Written to this path; a free name is taken when the file exists.
    Save(PathBuf),
    /// Written to this path in place of the file there: the save dialog asked and got a yes.
    Replace(PathBuf),
    /// Opened in the program the system has for it.
    Open {
        /// The person agreed to open a file that can be a program.
        confirmed: bool,
    },
}

impl FileTarget {
    /// The `path` the person chose in the save dialog, which asks before it takes the name of a
    /// file that exists.
    #[must_use]
    pub fn chosen(path: &Path) -> Self {
        // A name that is changed for safety is not the one the dialog asked about.
        let safe = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| tg_platform::file_safety::sanitize_filename(name) == name);
        if safe && path.is_file() {
            Self::Replace(path.to_path_buf())
        } else {
            Self::Save(path.to_path_buf())
        }
    }
}

/// What a transfer does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferKind {
    /// The file of a message is downloaded.
    File {
        /// The message and its media.
        item: MediaRef,
        /// What it is for.
        target: FileTarget,
    },
    /// A photo goes to the server.
    Photo {
        /// What to tell when it is set; empty tells nothing.
        done_text: String,
    },
}

/// A transfer that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    /// Number for [`crate::media::backend::MediaBackend::cancel_transfer`].
    pub id: u64,
    /// File name.
    pub name: String,
    /// What it does.
    pub kind: TransferKind,
    /// Bytes that are through.
    pub done: u64,
    /// Bytes of the whole file, 0 when not known.
    pub total: u64,
}

/// Why a transfer failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferError {
    /// The file may not be saved, or its message is gone.
    Refused(String),
    /// The file could not be created.
    NotWritten(String),
    /// It broke off, or the server refused.
    Broken(String),
}

/// A transfer that ended. A cancelled one is not reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedTransfer {
    /// What it did.
    pub kind: TransferKind,
    /// The file on the disk (none for a photo), or why it failed.
    pub result: Result<Option<PathBuf>, TransferError>,
}

/// How a transfer was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Started {
    /// It is done already.
    Done,
    /// It runs; [`crate::media::backend::MediaBackend::take_finished_transfers`] tells its end.
    Running,
}
