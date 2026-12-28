//! Forwards, polls, checklists, captions and scheduled messages the server answers later: what the
//! view says then, and how it gives refused content back (`ApiWrap::sendMessageFail`).

use tg_app_core::history::backend::{
    ForwardDraft, HistoryBackend, HistoryMessage, SendPlace, SubmitKind,
};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_core::user_error;

use super::HistoryWidget;
use super::compose::ComposeMode;
use super::compose_boxes::CreatePollBoxState;
use super::todo::EditTodoListBoxState;

/// How often a kept forward bar is looked for: the drafts file is read after the start.
const FORWARD_BAR_CHECK_SECS: f64 = 0.5;

/// What a message on its way to the server was made of, to give it back when it is refused.
pub(super) enum SubmittedContent {
    /// The forward bar ([`ComposeMode::Forward`]).
    Forward(ComposeMode),
    Poll(Box<CreatePollBoxState>),
    Checklist(Box<EditTodoListBoxState>),
}

/// Forwards, a poll or a checklist the server has not answered yet.
pub(super) struct SubmittedMessages {
    /// The place whose field they are from.
    place: SendPlace,
    /// The chat they are in (the discussion group for comments).
    pub(super) peer_id: PeerId,
    pub(super) local_ids: Vec<MsgId>,
    /// They wait in the list of scheduled messages, not in the chat.
    scheduled: bool,
    content: SubmittedContent,
    /// The server refused; the content waits until its chat is open and has room for it.
    pub(super) refused: bool,
}

impl HistoryWidget {
    /// Remembers what `messages` were made of when they go out in the background; `false` when they
    /// are sent already.
    pub(super) fn remember_submitted(
        &mut self,
        place: SendPlace,
        messages: &[HistoryMessage],
        content: SubmittedContent,
    ) -> bool {
        let local_ids: Vec<MsgId> = messages
            .iter()
            .filter(|m| m.id.is_local())
            .map(|m| m.id)
            .collect();
        if local_ids.is_empty() {
            return false;
        }
        self.submitted_messages.push(SubmittedMessages {
            place,
            peer_id: messages[0].peer_id,
            local_ids,
            scheduled: messages.iter().any(|m| m.extra.scheduled_date.is_some()),
            content,
            refused: false,
        });
        true
    }

    /// The server answered something other than an edit of a text or an Article.
    pub(super) fn settle_submit(
        &mut self,
        (peer_id, msg_id): (PeerId, MsgId),
        kind: SubmitKind,
        sent: Vec<MsgId>,
        error: Option<String>,
        backend: &dyn HistoryBackend,
        now_secs: f64,
    ) {
        let captioned_again = kind == SubmitKind::Caption
            && self.caption_box_answered((peer_id, msg_id), error.is_some());
        let submitted = self
            .submitted_messages
            .iter()
            .position(|s| s.peer_id == peer_id && s.local_ids.contains(&msg_id));
        if let Some(error) = error {
            if let Some(index) = submitted {
                self.submitted_messages[index].refused = true;
            }
            match kind {
                SubmitKind::Edit
                | SubmitKind::Article
                | SubmitKind::Caption
                | SubmitKind::Reschedule => {
                    self.show_user_error(user_error::edit_message(&error), now_secs);
                }
                SubmitKind::SendNow
                | SubmitKind::Forward
                | SubmitKind::Poll
                | SubmitKind::Checklist
                | SubmitKind::Media => {
                    self.show_send_failure_to(&error, peer_id, backend, now_secs);
                }
            }
            return;
        }
        let from_here = submitted.map(|index| self.submitted_messages.remove(index));
        let on_screen = match &from_here {
            Some(submitted) => submitted.place == self.field_place(),
            None => peer_id == self.active_peer,
        };
        if !on_screen {
            return;
        }
        let done = match kind {
            SubmitKind::Caption if captioned_again => return,
            SubmitKind::Caption => "Caption updated",
            SubmitKind::Reschedule => "Message rescheduled",
            SubmitKind::SendNow => "Scheduled message sent immediately",
            SubmitKind::Forward if from_here.is_some() => {
                // The tags go on the messages of the server, so the strip waits for their ids.
                let to_saved = backend
                    .peer_info(peer_id)
                    .is_some_and(|info| info.summary.is_saved_messages);
                if to_saved && !sent.is_empty() {
                    self.self_forwards_tagger
                        .show_for_forwarded(peer_id, sent, now_secs);
                    return;
                }
                "Messages forwarded"
            }
            SubmitKind::Poll if from_here.is_some() => "Poll created",
            SubmitKind::Checklist if from_here.is_some() => "Checklist created",
            _ => return,
        };
        self.show_toast(done, now_secs);
    }

    /// Whether the box with the caption of a photo or file is open.
    #[must_use]
    pub const fn is_caption_box_open(&self) -> bool {
        self.edit_caption_box.is_some()
    }

    /// The open caption box was submitted and waits for the server (tests). `false` without one.
    #[doc(hidden)]
    pub fn wait_for_caption(&mut self) -> bool {
        let Some(open) = &mut self.edit_caption_box else {
            return false;
        };
        open.saving = true;
        self.submitted_captions.push((open.peer_id, open.msg_id));
        true
    }

    /// The server answered a new caption. Returns whether another one is still to come.
    pub(super) fn caption_box_answered(
        &mut self,
        (peer_id, msg_id): (PeerId, MsgId),
        refused: bool,
    ) -> bool {
        // The box may have been closed and opened again: only the answer to its last caption is for
        // the box on screen.
        let captioned_again = self.caption_answered(peer_id, msg_id);
        if !captioned_again
            && let Some(open) = &mut self.edit_caption_box
            && (open.peer_id, open.msg_id) == (peer_id, msg_id)
            && open.saving
        {
            // `EditCaptionBox::save`: the box closes once the server has it and stays open with
            // its text otherwise.
            open.saving = false;
            if !refused {
                self.edit_caption_box = None;
            }
        }
        captioned_again
    }

    /// The answers for one message come in the order its captions were saved, so this one is for
    /// the oldest. Returns whether another one is still to come.
    fn caption_answered(&mut self, peer_id: PeerId, msg_id: MsgId) -> bool {
        let captions = &mut self.submitted_captions;
        if let Some(oldest) = captions.iter().position(|&c| c == (peer_id, msg_id)) {
            captions.remove(oldest);
        }
        captions.contains(&(peer_id, msg_id))
    }

    /// Keeps every forward bar for the next start.
    pub(super) fn save_forward_bars(&mut self, backend: &mut dyn HistoryBackend) {
        let bar = self.chat_compose_mut().mode.clone();
        if matches!(bar, ComposeMode::Forward { .. }) {
            self.forward_drafts.insert(self.active_peer, bar);
        }
        for (&peer_id, bar) in &self.forward_drafts {
            if let ComposeMode::Forward {
                from_peer,
                msg_ids,
                options,
                ..
            } = bar
            {
                let draft = ForwardDraft {
                    from_peer: *from_peer,
                    msg_ids: msg_ids.clone(),
                    options: *options,
                };
                backend.save_forward_draft(peer_id, Some(draft));
            }
        }
    }

    /// Puts the messages that waited for the forward bar since the last exit into it, over a text
    /// that may be in the field.
    pub(super) fn restore_forward_bar(
        &mut self,
        peer_id: PeerId,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) {
        let busy = !matches!(self.compose.mode, ComposeMode::Normal) || self.compose.is_recording();
        if busy || now_secs < self.forward_bar_check {
            return;
        }
        self.forward_bar_check = now_secs + FORWARD_BAR_CHECK_SECS;
        if let Some(draft) = backend.take_forward_draft(peer_id) {
            self.compose.mode = ComposeMode::Forward {
                from_peer: draft.from_peer,
                summary: super::forward_summary(&*backend, draft.from_peer, draft.msg_ids.len()),
                msg_ids: draft.msg_ids,
                options: draft.options,
            };
        }
    }

    /// Puts refused forwards back into the forward bar, and a refused poll or checklist into its
    /// box, once their chat is open and that place is free. Until then they stay in the chat as
    /// not sent.
    pub(super) fn give_back_submitted(&mut self, backend: &mut dyn HistoryBackend) {
        let ready = self.submitted_messages.iter().position(|s| {
            let free = match s.content {
                SubmittedContent::Forward(_) => self.field_is_free(),
                SubmittedContent::Poll(_) => self.poll_box.is_none(),
                SubmittedContent::Checklist(_) => self.todo_box.is_none(),
            };
            // A message the user deleted is not wanted back.
            let shown = s.scheduled
                || s.local_ids
                    .iter()
                    .any(|&id| self.find_loaded_message(id).is_some());
            s.refused && s.place == self.field_place() && free && shown
        });
        let Some(index) = ready else {
            return;
        };
        let SubmittedMessages {
            place,
            peer_id,
            local_ids,
            content,
            ..
        } = self.submitted_messages.remove(index);
        if place.is_chat() {
            let _ = backend.delete_messages(peer_id, &local_ids, false);
        }
        backend.discard_refused_send(&local_ids);
        self.remove_local_messages(&local_ids, backend);
        self.list_mut().look_again();
        match content {
            SubmittedContent::Forward(mode) => {
                // The answer can come while something is typed elsewhere.
                self.compose.mode = mode;
            }
            SubmittedContent::Poll(poll) => self.poll_box = Some(*poll),
            SubmittedContent::Checklist(list) => self.todo_box = Some(*list),
        }
    }
}
