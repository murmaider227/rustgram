//! Deleting and clearing chats with "Undo": the chats go from the screen at once, the server is asked
//! a few seconds later (`Dialogs::DeleteChatsWithUndo`, `HistoryView::ClearWithUndo`,
//! `Window::UndoToast`).
//!
//! The waiting is here and not at the note with "Undo": a window that is hidden draws nothing, and the
//! chats still go in time.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tg_app_core::dialogs::backend::DialogsBackend;
use tg_app_core::dialogs::removal::ChatsRemoval;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::convert::to_data_peer;
use crate::dialogs_delete::{folders_including_peer, remove_peer_from_folders};
use crate::session::LiveSession;

/// The answer of a request that was never sent: "Undo" was clicked, nobody is told of a failure.
pub(crate) const TAKEN_BACK: &str = "taken back with undo";

/// Where a chat is pinned: the lists, and what is over it in them.
pub(crate) type PinPlaces = Vec<(tg_data::FilterId, Vec<tg_data::DialogKey>)>;

/// What the chats of one removal wait for.
#[derive(Debug, Clone)]
pub(crate) struct Hold {
    /// Where the chats were pinned before any of them went.
    pins: Arc<HashMap<tg_data::PeerId, PinPlaces>>,
    until: Instant,
    /// `Some(undo)` once it is decided.
    decided: watch::Receiver<Option<bool>>,
}

impl Hold {
    /// Where `peer` was pinned.
    pub(crate) fn pins_of(&self, peer: tg_data::PeerId) -> Option<PinPlaces> {
        self.pins.get(&peer).cloned()
    }

    /// Waits for the time or for the decision; whether the chats go.
    pub(crate) async fn wait(mut self) -> bool {
        let decided = async {
            match self.decided.wait_for(Option::is_some).await {
                Ok(undo) => *undo != Some(true),
                // A newer removal took its place.
                Err(_) => true,
            }
        };
        tokio::time::timeout_at(self.until, decided)
            .await
            .unwrap_or(true)
    }
}

/// The removal that can still be undone, of all handles of one session.
#[derive(Debug, Clone, Default)]
pub(crate) struct Removals(Arc<Mutex<Option<watch::Sender<Option<bool>>>>>);

impl Removals {
    fn begin(&self, hold: Duration, handle: &tokio::runtime::Handle) -> Hold {
        let (decide, decided) = watch::channel(None);
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *waiting = Some(decide);
        let _runtime = handle.enter();
        Hold {
            pins: Arc::default(),
            until: Instant::now() + hold,
            decided,
        }
    }

    fn finish(&self, undo: bool) {
        let mut waiting = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(decide) = waiting.take() {
            let _ = decide.send(Some(undo));
        }
    }
}

pub(crate) fn remove_chats(
    live: &LiveSession,
    removal: &ChatsRemoval,
    hold: Duration,
) -> Result<(), String> {
    live.removals.finish(false);
    let mut hold = live.removals.begin(hold, live.runtime().tokio_handle());
    hold.pins = Arc::new(live.read_session(|s| {
        let peers = removal.chats.iter().map(|chat| to_data_peer(chat.peer_id));
        peers.map(|peer| (peer, s.pinned_places(peer))).collect()
    }));
    let mut held = live.clone();
    held.removal_hold = Some(hold.clone());
    let mut refused = Ok(());
    for chat in &removal.chats {
        let peer = chat.peer_id;
        // Asked now: a chat that is gone is in no folder.
        let folders = if chat.remove_from_folders {
            folders_including_peer(live, peer)
        } else {
            Vec::new()
        };
        let stop_bot = chat.stop_bot && !DialogsBackend::is_peer_blocked(live, peer);
        if stop_bot || !folders.is_empty() {
            let (live, hold) = (live.clone(), hold.clone());
            live.runtime().tokio_handle().clone().spawn(async move {
                if !hold.wait().await {
                    return;
                }
                let _ = tokio::task::spawn_blocking(move || {
                    // The chat goes whether or not the block does (`blockedPeers().block`).
                    if stop_bot && let Err(error) = live.set_blocked(peer, true, None) {
                        tracing::warn!("the bot was not blocked: {error}");
                    }
                    remove_peer_from_folders(&live, peer, folders);
                })
                .await;
            });
        }
        refused = refused.and(if removal.just_clear {
            crate::dialogs_delete::clear_history_for(&held, peer, chat.revoke)
        } else {
            held.delete_whole_chat(peer, chat.revoke)
        });
    }
    refused
}

impl LiveSession {
    /// Decides about the removal that waits: brings the chats back, or asks the server now.
    pub(crate) fn finish_held_removal(&self, undo: bool) {
        self.removals.finish(undo);
    }
}
