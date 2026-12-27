//! Ids of viewed view-once and timed media whose view the server has not confirmed yet.
//!
//! Not in Telegram Desktop, which loses such a report when it quits. Only ids are stored, encrypted
//! like every file of the account; Telegram Desktop ignores the file.

use std::path::PathBuf;
use std::sync::Arc;

use tg_crypto::AuthKey;

use crate::account::SharedMap;
use crate::error::Result;
use crate::peer_id::PeerId;
use crate::qdatastream::QDataStreamWriter;
use crate::tdf::{clear_name, read_encrypted_file, write_encrypted_file};

const FILE_NAME: &str = "rustgram_viewed";

/// The file with the ids. See [`crate::DraftsStore::viewed_media`].
#[derive(Debug, Clone)]
pub struct ViewedMediaStore {
    base_path: PathBuf,
    local_key: AuthKey,
    shared_map: Arc<SharedMap>,
}

impl ViewedMediaStore {
    pub(crate) fn new(base_path: PathBuf, local_key: AuthKey, shared_map: Arc<SharedMap>) -> Self {
        Self {
            base_path,
            local_key,
            shared_map,
        }
    }

    /// The stored messages (chat, message id); none when there is no readable file.
    #[must_use]
    pub fn read(&self) -> Vec<(PeerId, i64)> {
        let Ok(file) = read_encrypted_file(FILE_NAME, &self.base_path, &self.local_key) else {
            return Vec::new();
        };
        let mut stream = file.stream();
        let mut ids = Vec::new();
        while let (Ok(peer), Ok(msg)) = (stream.read_u64(), stream.read_i64()) {
            ids.push((PeerId(peer), msg));
        }
        ids
    }

    /// Replaces the stored messages; without any the file goes.
    pub fn write(&self, ids: &[(PeerId, i64)]) -> Result<()> {
        // Held while writing: the files of an account that logs out must not come back.
        let shared = self.shared_map.lock();
        if shared.closed {
            return Ok(());
        }
        if ids.is_empty() {
            clear_name(FILE_NAME, &self.base_path);
            return Ok(());
        }
        let mut payload = QDataStreamWriter::new();
        for &(peer, msg) in ids {
            payload.write_u64(peer.0);
            payload.write_i64(msg);
        }
        write_encrypted_file(
            FILE_NAME,
            &self.base_path,
            &payload.into_bytes(),
            &self.local_key,
        )
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::AccountStorage;
    use crate::domain::DomainStorage;

    #[test]
    fn ids_come_back_encrypted_and_the_file_goes_with_the_last_one() {
        let dir = TempDir::new().expect("tempdir");
        let key = DomainStorage::create_fresh(dir.path(), "data")
            .expect("domain")
            .local_key()
            .clone();
        let open = || AccountStorage::open(dir.path(), "data", 0, key.clone()).expect("open");
        let account = open();
        let store = account.drafts_store().viewed_media();
        assert!(store.read().is_empty());

        let ids = [(PeerId::from_user(201), 5), (PeerId::from_user(201), 9)];
        store.write(&ids).expect("write");
        assert_eq!(open().drafts_store().viewed_media().read(), ids);
        let files = || {
            std::fs::read_dir(account.base_path())
                .expect("account folder")
                .filter_map(|f| f.ok().map(|f| f.path()))
                .filter(|f| f.to_string_lossy().contains(FILE_NAME))
                .collect::<Vec<_>>()
        };
        let raw = std::fs::read(&files()[0]).expect("file");
        let plain = 201u64.to_be_bytes();
        assert!(!raw.windows(plain.len()).any(|part| part == plain));

        store.write(&[]).expect("clear");
        assert!(files().is_empty());
        account.drafts_store().close();
        store.write(&ids).expect("ignored");
        assert!(files().is_empty(), "the account logged out");
    }
}
