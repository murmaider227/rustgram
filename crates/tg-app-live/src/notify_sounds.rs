//! Files of the uploaded notification sounds that some chat, topic or kind of chat has
//! (`NotifySettings::cacheSound`, `NotifySettings::lookupRingtone` in
//! `data/notify/data_notify_settings.cpp`; `Api::Ringtones`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tg_api::RpcClient;
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};
use tracing::debug;

use crate::session::LiveSession;

/// How long a load that failed is not tried again.
const RETRY_DELAY: Duration = Duration::from_secs(60);

/// The sounds of one account.
#[derive(Debug, Default)]
pub(crate) struct NotifySounds {
    files: BTreeMap<u64, Vec<u8>>,
    /// Asked for; `None`: running or not among the saved sounds, so the default one is played.
    asked: BTreeMap<u64, Option<Instant>>,
}

/// The file of `sound_id` when it is here.
pub(crate) fn bytes(live: &LiveSession, sound_id: u64) -> Option<Vec<u8>> {
    let sounds = live.bridge_state().notify_sounds.lock().ok()?;
    sounds.files.get(&sound_id).cloned()
}

/// Loads the files of `wanted` that are not here, in the background.
pub(crate) fn load(live: &LiveSession, wanted: &BTreeSet<u64>) {
    if wanted.is_empty() || !live.runtime().is_ready() {
        return;
    }
    let bridge = Arc::clone(live.bridge_state());
    let missing: BTreeSet<u64> = {
        let Ok(mut sounds) = bridge.notify_sounds.lock() else {
            return;
        };
        let now = Instant::now();
        let missing: BTreeSet<u64> = wanted
            .iter()
            .copied()
            .filter(|id| match sounds.asked.get(id) {
                Some(None) => false,
                Some(Some(retry_at)) => now >= *retry_at,
                None => true,
            })
            .collect();
        sounds.asked.extend(missing.iter().map(|&id| (id, None)));
        missing
    };
    if missing.is_empty() {
        return;
    }
    let rpc = live.runtime().rpc().clone();
    live.runtime().tokio_handle().spawn(async move {
        let failed = |ids: &mut dyn Iterator<Item = u64>| {
            if let Ok(mut sounds) = bridge.notify_sounds.lock() {
                let retry_at = Some(Instant::now() + RETRY_DELAY);
                sounds.asked.extend(ids.map(|id| (id, retry_at)));
            }
        };
        let saved = match rpc
            .invoke(&tl_fns::account::GetSavedRingtones { hash: 0 })
            .await
        {
            Ok(tl_enums::account::SavedRingtones::SavedRingtones(saved)) => saved.ringtones,
            Ok(tl_enums::account::SavedRingtones::NotModified) => Vec::new(),
            Err(error) => {
                debug!(%error, "account.getSavedRingtones failed");
                failed(&mut missing.iter().copied());
                return;
            }
        };
        for document in saved {
            let tl_enums::Document::Document(document) = document else {
                continue;
            };
            let id = document.id as u64;
            if !missing.contains(&id) {
                continue;
            }
            let location = tl_enums::InputFileLocation::InputDocumentFileLocation(
                tl_types::InputDocumentFileLocation {
                    id: document.id,
                    access_hash: document.access_hash,
                    file_reference: document.file_reference,
                    thumb_size: String::new(),
                },
            );
            let size = u64::try_from(document.size).ok();
            let loaded =
                crate::media::download_file_bytes_async(&rpc, document.dc_id, location, size).await;
            match loaded {
                Ok(file) => {
                    if let Ok(mut sounds) = bridge.notify_sounds.lock() {
                        sounds.files.insert(id, file);
                    }
                }
                Err(error) => {
                    debug!(%error, "a notification sound did not load");
                    failed(&mut std::iter::once(id));
                }
            }
        }
    });
}
