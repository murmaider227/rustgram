//! The file dialog, the clipboard and the pointer of the system, for files that go into a chat.

use std::path::PathBuf;
use std::sync::Arc;

use tg_app_history::history::file_entry::{ClipboardFiles, FileSources, pick_file, pick_files};

/// The real system. Only the live app has it: demo mode offers sample files.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemFiles;

impl FileSources for SystemFiles {
    fn pick(&self, media_only: bool) -> Vec<PathBuf> {
        pick_files(media_only, tg_platform::pointer::active_window())
    }

    fn pick_one(&self) -> Option<PathBuf> {
        pick_file(tg_platform::pointer::active_window())
    }

    fn clipboard(&self) -> ClipboardFiles {
        let (paths, picture) = tg_app_live::clipboard_files::read();
        ClipboardFiles {
            paths,
            picture: picture.map(Arc::new),
        }
    }

    fn pointer(&self) -> Option<(f64, f64)> {
        tg_platform::pointer::position()
    }
}
