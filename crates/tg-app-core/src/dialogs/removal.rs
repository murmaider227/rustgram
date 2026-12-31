//! Chats that go with an "Undo" (`dialogs/dialogs_undo.cpp`, `history/history_undo.cpp`,
//! `dialogs/dialogs_archive.cpp`).

use super::backend::{DialogListQuery, DialogsBackend};
use crate::stand_in::types::{FilterId, PeerId};

const MAIN: DialogListQuery = DialogListQuery::Filter(FilterId::ALL);

/// One chat to delete, to leave or to clear (`Dialogs::ChatToDelete`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatToRemove {
    /// The chat.
    pub peer_id: PeerId,
    /// For the others too.
    pub revoke: bool,
    /// A bot is stopped.
    pub stop_bot: bool,
    /// The chat is taken out of the folders that name it.
    pub remove_from_folders: bool,
}

/// What one "Undo" brings back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatsRemoval {
    /// The chats.
    pub chats: Vec<ChatToRemove>,
    /// Only the messages go, the chats stay.
    pub just_clear: bool,
}

impl ChatsRemoval {
    /// Does it at once, without a way back; the first refusal.
    pub fn now<B: DialogsBackend + ?Sized>(&self, backend: &mut B) -> Result<(), String> {
        let mut refused = Ok(());
        for chat in &self.chats {
            // The chat goes whether or not the block did (`blockedPeers().block`).
            if chat.stop_bot
                && !backend.is_peer_blocked(chat.peer_id)
                && let Err(error) = backend.report_spam_and_block(chat.peer_id, false, false)
            {
                tracing::warn!("the bot was not blocked: {error}");
            }
            if chat.remove_from_folders {
                backend.remove_peer_from_all_folders(chat.peer_id);
            }
            refused = refused.and(if self.just_clear {
                backend.clear_history_for(chat.peer_id, chat.revoke)
            } else {
                backend.delete_chat(chat.peer_id, chat.revoke)
            });
        }
        refused
    }
}

/// Chats that went into the archive, and what "Undo" needs to bring them back
/// (`Dialogs::ArchiveChats`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedChats {
    /// The chats.
    pub chats: Vec<PeerId>,
    /// The pinned chats before.
    pins: Vec<PeerId>,
}

impl ArchivedChats {
    /// Puts `chats` into the archive; those that are there stay. `None` when nothing changed.
    pub fn archive<B: DialogsBackend + ?Sized>(backend: &mut B, chats: &[PeerId]) -> Option<Self> {
        let pins = backend.pinned_chats();
        let is_archived =
            |backend: &B, peer| backend.dialog_by_peer(peer).is_none_or(|row| row.archived);
        let mut archived = Vec::new();
        for &peer in chats {
            if !is_archived(backend, peer) && backend.toggle_archive(peer) {
                archived.push(peer);
            }
        }
        let chats = archived;
        (!chats.is_empty()).then_some(Self { chats, pins })
    }

    /// Takes them out of the archive again, and pins those that were pinned (`RestorePins`).
    pub fn restore<B: DialogsBackend + ?Sized>(&self, backend: &mut B) {
        for &peer in &self.chats {
            if backend.dialog_by_peer(peer).is_some_and(|row| row.archived) {
                backend.toggle_archive(peer);
            }
        }
        for (place, &peer) in self.pins.iter().enumerate() {
            let now = backend.pinned_chats();
            let is_back = backend
                .dialog_by_peer(peer)
                .is_some_and(|row| !row.archived);
            if !self.chats.contains(&peer) || !is_back || now.contains(&peer) {
                continue;
            }
            // It comes to the top, and goes to its place from there.
            if backend.toggle_pin(peer, MAIN) && place.min(now.len()) > 0 {
                backend.reorder_pinned(MAIN, 0, place.min(now.len()));
            }
        }
    }
}
