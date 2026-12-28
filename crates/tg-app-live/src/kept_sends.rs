//! Messages without typed text that are still being sent when the application closes: they cannot
//! become a text draft like those of [`crate::exit_drafts`], but none of them goes silently.
//!
//! Messages forwarded into a chat go back into its forward bar (`Data::ForwardDraft`). Everything
//! else, and a forward without a place there, is named in a note shown once after the next start.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tg_data::{FullMsgId as DataFullMsgId, MessageFlags, MsgId as DataMsgId, PeerId as DataPeerId};
use tg_storage::DraftKey as StoredKey;
use tg_storage::account::{StoredDraft, StoredForward};

use tg_app_core::history::backend::{HistoryMedia, HistoryMessage};
use tg_app_core::history::pending_sends::{ForwardDraft, SubmitKind};
use tg_app_core::history::sections_model::{ForwardOptions, ThreadKey};
use tg_app_core::stand_in::types::{MsgId, PeerId};

use crate::convert::{
    from_data_peer, message_to_history_message, now_unix_i32, peer_display_title, to_data_peer,
};
use crate::local_drafts::{stored_peer, ui_peer};
use crate::session::LiveSession;

/// Most messages one forward request takes.
const MAX_FORWARD: usize = 100;

/// A forward into a chat itself that the server has not taken.
pub(crate) struct ChatForward {
    pub to: PeerId,
    pub draft: ForwardDraft,
    /// The pending copy of each message, when it had one.
    pub copies: Vec<Option<DataMsgId>>,
    /// Local id the answer is known by.
    pub first: DataMsgId,
    /// It goes into the chat itself, as the forward bar does it.
    pub plain: bool,
    /// The server or the closing application refused it.
    pub refused: bool,
}

#[derive(Default)]
struct Kept {
    sending: Vec<ChatForward>,
    /// Messages for the forward bars of the chats.
    bars: HashMap<PeerId, ForwardDraft>,
    /// The note about the last exit, until it was shown.
    note: String,
}

/// Forwards under way, and what is left of the last exit.
#[derive(Clone, Default)]
pub(crate) struct KeptSends(Arc<Mutex<Kept>>);

impl KeptSends {
    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn begin_forward(&self, forward: ChatForward) {
        self.lock().sending.push(forward);
    }

    /// The server answered; a refused forward stays as long as its copies are in the chat.
    pub(crate) fn forward_answered(&self, first: DataMsgId, taken: bool) {
        let mut kept = self.lock();
        if taken {
            kept.sending.retain(|f| f.first != first);
        } else if let Some(forward) = kept.sending.iter_mut().find(|f| f.first == first) {
            forward.refused = true;
        }
    }

    /// Whether `id` is a copy of a forwarded message: its text was not typed here.
    pub(crate) fn is_forward_copy(&self, id: DataFullMsgId) -> bool {
        let peer = from_data_peer(id.peer);
        let kept = self.lock();
        let mut forwards = kept.sending.iter().filter(|f| f.to == peer);
        forwards.any(|f| f.copies.contains(&Some(id.msg)))
    }

    /// Brings back what the drafts file of `peer` holds; whether there was something.
    pub(crate) fn restore(&self, peer: DataPeerId, draft: &StoredDraft) -> bool {
        let mut kept = self.lock();
        if draft.key == StoredKey::unsent_note() {
            add_lines(&mut kept.note, &draft.text);
            return true;
        }
        let Some(forward) = &draft.forward else {
            return false;
        };
        kept.bars
            .entry(from_data_peer(peer))
            .or_insert_with(|| ForwardDraft {
                from_peer: ui_peer(forward.from_peer_id),
                msg_ids: forward
                    .msg_ids
                    .iter()
                    .filter_map(|&id| i32::try_from(id).ok().map(MsgId))
                    .collect(),
                options: ForwardOptions {
                    drop_author: forward.drop_author,
                    drop_media_captions: forward.drop_captions,
                },
            });
        true
    }
}

fn add_lines(text: &mut String, more: &str) {
    if !text.is_empty() && !more.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str(more);
}

/// What the note says, collected at exit.
#[derive(Default)]
pub(crate) struct UnsentNote {
    not_sent: Vec<String>,
    maybe_sent: Vec<String>,
}

impl UnsentNote {
    pub(crate) fn add(&mut self, line: String, maybe_sent: bool) {
        if maybe_sent {
            self.maybe_sent.push(line);
        } else {
            self.not_sent.push(line);
        }
    }

    pub(crate) fn into_text(self) -> String {
        let mut text = String::new();
        for (heading, lines) in [
            ("Rustgram closed before this was sent:", self.not_sent),
            (
                "This was being sent when Rustgram closed. Look at the chat before you send it \
                 again:",
                self.maybe_sent,
            ),
        ] {
            if !lines.is_empty() {
                add_lines(&mut text, &format!("{heading}\n• {}", lines.join("\n• ")));
            }
        }
        text
    }
}

/// Names a message by what it holds.
fn name_of(message: &HistoryMessage) -> String {
    let quoted = |name: &str, text: &str| format!("{name} “{}”", text.trim());
    let list = |items: Vec<&str>| match items.is_empty() {
        true => String::new(),
        false => format!(" ({})", items.join(", ")),
    };
    match &message.media {
        Some(HistoryMedia::Poll(poll)) => {
            let answers = poll.options.iter().map(|o| o.text.as_str()).collect();
            quoted("Poll", &poll.question) + &list(answers)
        }
        Some(HistoryMedia::TodoList(todo)) => {
            let tasks = todo.items.iter().map(|i| i.text.text.as_str()).collect();
            quoted("Checklist", &todo.title.text) + &list(tasks)
        }
        Some(HistoryMedia::Location(place)) => match &place.venue_title {
            Some(title) => quoted("Place", title),
            None => format!("Location {:.5}, {:.5}", place.lat, place.lon),
        },
        Some(HistoryMedia::Contact(contact)) => quoted("Contact", &contact.full_name()),
        Some(HistoryMedia::Sticker(_)) => message.preview_snippet(),
        Some(_) if !message.text.text.trim().is_empty() => {
            let mut bare = message.clone();
            bare.text = tg_text::TextWithEntities::default();
            quoted(
                &format!("{} with the caption", bare.preview_snippet()),
                &message.text.text,
            )
        }
        _ => message.preview_snippet(),
    }
}

impl LiveSession {
    fn title(&self, peer: PeerId) -> String {
        self.read_session(|s| peer_display_title(s, to_data_peer(peer)))
    }

    fn forward_name(&self, from: PeerId, count: usize) -> String {
        let from = self.title(from);
        if count == 1 {
            format!("A message forwarded from {from}")
        } else {
            format!("{count} messages forwarded from {from}")
        }
    }

    /// Names messages of a list outside the chat itself that were not sent.
    pub(crate) fn note_unsent_in_section(
        &self,
        note: &mut UnsentNote,
        (to, scheduled): (PeerId, bool),
        kind: SubmitKind,
        messages: &[HistoryMessage],
        maybe_sent: bool,
    ) {
        let what = match messages {
            [] => return,
            _ if kind == SubmitKind::Forward => match messages.len() {
                1 => "A forwarded message".to_owned(),
                count => format!("{count} forwarded messages"),
            },
            [message, ..] => name_of(message),
        };
        let list = if scheduled { " (scheduled)" } else { "" };
        note.add(format!("{what} to {}{list}", self.title(to)), maybe_sent);
    }

    /// Names new terms for a suggested post.
    pub(crate) fn note_unsent_terms(&self, note: &mut UnsentNote, to: PeerId, maybe_sent: bool) {
        let title = self.title(to);
        note.add(
            format!("New terms for a suggested post in {title}"),
            maybe_sent,
        );
    }

    /// Everything in the chats themselves that has no text to become a draft. Call when the texts
    /// are in their drafts: a forward bar and a reply do not fit into one field.
    pub(crate) fn keep_unsent_in_chats(&mut self, note: &mut UnsentNote) {
        self.keep_unsent_forwards(note);
        let sends = self.sends.clone();
        let media: Vec<(PeerId, HistoryMessage, bool)> = self.write_session(|s| {
            let ids = s.unsent_message_ids();
            let ids = ids.into_iter().filter(|&id| sends.is_local_media(id));
            ids.filter_map(|id| {
                let message = s.message(id)?;
                let maybe_sent = message.flags.contains(MessageFlags::BEING_SENT);
                let mut shown = message_to_history_message(s, message);
                shown.media = sends.take_local_media(id).or(shown.media);
                s.delete_messages(id.peer, &[id.msg]);
                Some((from_data_peer(id.peer), shown, maybe_sent))
            })
            .collect()
        });
        for (to, message, maybe_sent) in media {
            let line = format!("{} to {}", name_of(&message), self.title(to));
            note.add(line, maybe_sent);
        }
        for (peer, what, maybe_done) in self.submits.unsaved_at_exit() {
            note.add(format!("{what} in {}", self.title(peer)), maybe_done);
        }
    }

    fn keep_unsent_forwards(&mut self, note: &mut UnsentNote) {
        let sending = std::mem::take(&mut self.kept_sends.lock().sending);
        for forward in sending {
            let ChatForward {
                to,
                mut draft,
                copies,
                plain,
                refused,
                ..
            } = forward;
            // A copy the user deleted is not wanted back; a refused message without a copy was
            // reported when it was refused.
            let peer = to_data_peer(to);
            let wanted: Vec<bool> = self.write_session(|s| {
                let shown = |id: DataMsgId| s.message(DataFullMsgId::new(peer, id)).is_some();
                let some_left = copies.iter().flatten().any(|&id| shown(id));
                let wanted = copies
                    .iter()
                    .map(|copy| copy.map_or(some_left || !refused, shown))
                    .collect();
                let copies: Vec<DataMsgId> = copies.iter().flatten().copied().collect();
                s.delete_messages(peer, &copies);
                wanted
            });
            let mut wanted = wanted.into_iter();
            draft.msg_ids.retain(|_| wanted.next().unwrap_or(false));
            if draft.msg_ids.is_empty() {
                continue;
            }
            let what = self.forward_name(draft.from_peer, draft.msg_ids.len());
            let kept = plain && self.put_in_forward_bar(to, draft);
            // The one in the bar is in sight; only that it may be there already is not.
            if !kept || !refused {
                note.add(format!("{what} to {}", self.title(to)), !refused);
            }
        }
    }

    /// Whether `draft` found a place in the forward bar of `to`.
    fn put_in_forward_bar(&mut self, to: PeerId, mut draft: ForwardDraft) -> bool {
        let replies = self
            .load_rich_draft_live(ThreadKey::Main(to))
            .is_some_and(|d| d.reply_to.is_some());
        let there = self.kept_sends.lock().bars.get(&to).cloned();
        if let Some(there) = there {
            let alike = there.from_peer == draft.from_peer && there.options == draft.options;
            if !alike || there.msg_ids.len() + draft.msg_ids.len() > MAX_FORWARD {
                return false;
            }
            let before = draft.msg_ids.clone();
            let later = there.msg_ids.into_iter().filter(|id| !before.contains(id));
            draft.msg_ids.extend(later);
        } else if replies {
            return false;
        }
        self.save_forward_draft_live(to, Some(draft));
        true
    }

    /// Keeps the forward bar of a chat for the next start.
    pub(crate) fn save_forward_draft_live(&self, peer: PeerId, draft: Option<ForwardDraft>) {
        let stored = draft.as_ref().map(|draft| StoredForward {
            from_peer_id: stored_peer(to_data_peer(draft.from_peer)),
            msg_ids: draft.msg_ids.iter().map(|id| i64::from(id.0)).collect(),
            drop_author: draft.options.drop_author,
            drop_captions: draft.options.drop_media_captions,
        });
        let before = {
            let mut kept = self.kept_sends.lock();
            match draft {
                Some(draft) => kept.bars.insert(peer, draft),
                None => kept.bars.remove(&peer),
            }
        };
        if stored.is_none() && before.is_none() {
            return;
        }
        let stored = stored.map(|forward| StoredDraft {
            date: now_unix_i32(),
            forward: Some(forward),
            ..StoredDraft::default()
        });
        self.local_drafts
            .set_stored(to_data_peer(peer), StoredKey::forward_bar(), stored);
    }

    /// See [`tg_app_core::history::backend::HistoryBackend::take_forward_draft`].
    pub(crate) fn take_forward_draft_live(&self, peer: PeerId) -> Option<ForwardDraft> {
        let draft = self.kept_sends.lock().bars.get(&peer).cloned()?;
        self.save_forward_draft_live(peer, None);
        let from = draft.from_peer;
        if draft.msg_ids.iter().any(|id| id.is_old_part()) && self.old_group(from).is_none() {
            // Since the start nobody asked where this group came from.
            let live = self.clone();
            self.runtime().tokio_handle().spawn_blocking(move || {
                crate::profile_info_extras::load_full_peer(&live, from);
            });
        }
        Some(draft)
    }

    /// Keeps the note for the next start, after the one that was not shown yet.
    pub(crate) fn save_unsent_note(&self, note: UnsentNote) {
        let note = note.into_text();
        if note.is_empty() {
            return;
        }
        let text = {
            let mut kept = self.kept_sends.lock();
            add_lines(&mut kept.note, &note);
            kept.note.clone()
        };
        self.store_note(Some(text));
    }

    /// See [`tg_app_core::history::backend::HistoryBackend::take_unsent_note`].
    pub(crate) fn take_unsent_note_live(&self) -> Option<String> {
        let note = std::mem::take(&mut self.kept_sends.lock().note);
        if note.is_empty() {
            return None;
        }
        self.store_note(None);
        Some(note)
    }

    fn store_note(&self, text: Option<String>) {
        let own = self.read_session(|s| s.self_peer_id());
        let stored = text.map(|text| StoredDraft {
            text,
            ..StoredDraft::default()
        });
        self.local_drafts
            .set_stored(own, StoredKey::unsent_note(), stored);
    }
}
