//! Sounds the user replaced with files of their own (`Core::Settings::getSoundPath`,
//! `_soundOverrides` in `core/core_settings.cpp`). They belong to the program, not to an account.

use std::collections::BTreeMap;
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};

static PATHS: RwLock<BTreeMap<String, String>> = RwLock::new(BTreeMap::new());
static VERSION: AtomicU64 = AtomicU64::new(0);

/// The saved replacements, by the key of the sound (`msg_incoming`, `call_incoming`, ...).
pub fn set(paths: &BTreeMap<String, String>) {
    if let Ok(mut known) = PATHS.write()
        && *known != *paths
    {
        known.clone_from(paths);
        VERSION.fetch_add(1, Ordering::AcqRel);
    }
}

/// Moves when a replacement was set or taken back: what was decoded before is old.
#[must_use]
pub fn version() -> u64 {
    VERSION.load(Ordering::Acquire)
}

/// The file played instead of the sound `key`; `None` when there is none or it cannot be read.
#[must_use]
pub fn replaced(key: &str) -> Option<Vec<u8>> {
    let path = PATHS.read().ok()?.get(key).cloned()?;
    match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(error) => {
            tracing::warn!(%error, key, "the file that replaces a sound cannot be read");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_sound_is_read_from_its_file() {
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("ding.mp3");
        std::fs::write(&file, crate::notifications::sound::DEFAULT_SOUND_MP3).expect("write");
        let before = version();
        set(&BTreeMap::from([
            ("test_sound".to_owned(), file.to_string_lossy().into_owned()),
            ("test_gone".to_owned(), "/nowhere/ding.mp3".to_owned()),
        ]));
        assert!(version() > before);
        assert_eq!(
            replaced("test_sound").as_deref(),
            Some(crate::notifications::sound::DEFAULT_SOUND_MP3)
        );
        assert_eq!(replaced("test_gone"), None);
        assert_eq!(replaced("msg_incoming"), None);
        set(&BTreeMap::new());
        assert_eq!(replaced("test_sound"), None);
    }
}
