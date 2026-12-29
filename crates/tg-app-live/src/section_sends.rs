//! Sends into topics, comments, channel direct messages and scheduled messages: like
//! [`crate::optimistic_send`] they show at once and go out in the background.
//!
//! These lists have their own caches and are not a part of the chat's history, so what is still
//! being sent waits here and is added when a list is read:
//!
//! 1. [`LiveSession::queue_section_send`] keeps the pending messages and puts the send into the
//!    runtime's send / edit / delete lane, so everything sent in a chat keeps its order.
//! 2. A task notes the server's answer and wakes the UI.
//! 3. The next read of any of the lists settles it ([`LiveSession::settle_section_sends`]): the
//!    sent message takes the place of the pending one, a refused one waits until its text is back
//!    in a field or in a draft (`ApiWrap::sendMessage`, `fail`). Of a long text sent only in part
//!    the sent parts stay and the rest comes back.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tg_api::{SendMessageOutcome, SendOptions};
use tg_data::MsgId as DataMsgId;
use tg_session::SessionError;
use tg_text::{EntityInText, TextWithEntities};
use tg_tl::{enums as tl_enums, functions as tl_fns};

use tg_app_core::core_types::dto::monoforum::SuggestOptions;
use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::backend::HistoryMessage;
use tg_app_core::history::pending_sends::{
    BackgroundFailure, FinishedSubmit, RefusedSend, SendPlace, SubmitKind,
};
use tg_app_core::history::sections_model::{ReplyQuote, ThreadKey};
use tg_app_core::stand_in::types::{MsgId, PeerId};

use crate::background_sends::{LaneAnswer, SectionRequest, note_sent_polls, sent_message_ids};
use crate::convert::{
    from_data_msg, from_data_peer, message_to_history_message, to_data_msg, to_data_peer,
    ui_text_to_tl_entities,
};
use crate::exit_drafts::Unsent;
use crate::kept_sends::UnsentNote;
use crate::optimistic_send::{QueuedSendExtras, local_message, send_error_text, sent_ids};
use crate::session::LiveSession;

/// What the user sent, kept to give it back.
#[derive(Debug, Clone, Default)]
pub(crate) struct SentContent {
    /// Text as typed (not cut into parts).
    pub text: TextWithEntities,
    /// Message it answers.
    pub reply_to: Option<MsgId>,
    /// Quoted part of that message.
    pub reply_quote: Option<ReplyQuote>,
    /// Its link preview was removed.
    pub no_webpage: bool,
    /// Offer of a suggested post.
    pub suggest: Option<SuggestOptions>,
    /// The post that only gets new terms.
    pub change_of: Option<MsgId>,
    /// The message holds no typed text (a forward, a poll, a place): refused, it stays in its list
    /// as not sent, and [`FinishedSubmit`] says why.
    pub not_text: bool,
    /// What it is then.
    pub kind: SubmitKind,
}

/// A text for [`LiveSession::queue_section_send`].
pub(crate) struct SectionText {
    /// List that shows it.
    pub place: SendPlace,
    /// Chat it goes to (the discussion group for comments).
    pub target: PeerId,
    /// The text and what goes with it.
    pub content: SentContent,
    /// `reply_to` of the request.
    pub reply: Option<tl_enums::InputReplyTo>,
    /// Peer the message is sent as.
    pub send_as: Option<PeerId>,
    /// Other options of the request.
    pub options: SendOptions,
}

/// The server's answer to one send: the parts it took.
#[derive(Debug, Default)]
struct Answer {
    updates: Vec<tl_enums::Updates>,
    /// Server id of each pending message.
    sent: Vec<Option<DataMsgId>>,
    /// Why the parts after those of `updates` were refused.
    error: Option<String>,
}

impl Answer {
    fn refused(error: String) -> Self {
        Self {
            error: Some(error),
            ..Self::default()
        }
    }

    fn of_text(result: Result<SendMessageOutcome, SessionError>, locals: &[DataMsgId]) -> Self {
        let error = result.as_ref().err().map(send_error_text);
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(SessionError::SendMessagePartly { sent, .. }) => *sent,
            Err(_) => return Self::refused(error.unwrap_or_default()),
        };
        Self {
            sent: sent_ids(&outcome, locals),
            updates: outcome.updates,
            error,
        }
    }
}

#[derive(Debug)]
enum State {
    Sending,
    Answered(Answer),
    /// Not sent; holds the error until it was shown.
    Refused(Option<String>),
}

#[derive(Debug)]
struct SectionSend {
    place: SendPlace,
    target: PeerId,
    messages: Vec<HistoryMessage>,
    /// Files the user cancelled: they are not shown while the others are sent.
    cancelled: Vec<MsgId>,
    /// Text of each message as it was sent.
    parts: Vec<String>,
    content: SentContent,
    state: State,
}

impl SectionSend {
    /// Takes the first `count` messages out: the server has them. Their text goes with them.
    fn take_sent(&mut self, count: usize) -> Vec<HistoryMessage> {
        let count = count.min(self.messages.len());
        let parts: Vec<String> = self.parts.drain(..count.min(self.parts.len())).collect();
        self.content.text = rest_of(&self.content.text, &parts);
        self.messages.drain(..count).collect()
    }

    /// The messages that are still in their list.
    fn shown(&self) -> impl Iterator<Item = &HistoryMessage> {
        self.messages
            .iter()
            .filter(|m| !self.cancelled.contains(&m.id))
    }

    fn local_ids(&self) -> Vec<MsgId> {
        self.messages.iter().map(|m| m.id).collect()
    }
}

/// A sent message on its way into the cache of its list.
pub(crate) struct SentInSection<'a> {
    pub place: SendPlace,
    pub target: PeerId,
    /// The message as it was shown while it was sent.
    pub pending: HistoryMessage,
    pub sent_id: Option<DataMsgId>,
    pub updates: &'a [tl_enums::Updates],
    pub suggest: Option<&'a SuggestOptions>,
}

/// The sends of one session that are not settled yet.
#[derive(Clone, Default)]
pub(crate) struct SectionSends(Arc<Mutex<Vec<SectionSend>>>);

impl SectionSends {
    fn lock(&self) -> MutexGuard<'_, Vec<SectionSend>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn pending(&self, shown: impl Fn(SendPlace, PeerId) -> bool) -> Vec<HistoryMessage> {
        self.lock()
            .iter()
            .filter(|send| shown(send.place, send.target))
            .flat_map(|send| send.shown().cloned())
            .collect()
    }

    /// Takes the message of a cancelled file out of its list; `next` has the caption now. `false`
    /// when it is not here.
    pub(crate) fn cancel_message(
        &self,
        id: MsgId,
        next: Option<(MsgId, &TextWithEntities)>,
    ) -> bool {
        let mut sends = self.lock();
        let is_here = |send: &&mut SectionSend| send.messages.iter().any(|m| m.id == id);
        let Some(send) = sends.iter_mut().find(is_here) else {
            return false;
        };
        send.cancelled.push(id);
        if let Some((next, caption)) = next
            && let Some(message) = send.messages.iter_mut().find(|m| m.id == next)
        {
            message.text = caption.clone();
        }
        true
    }

    /// Sends without an answer.
    pub(crate) fn in_flight(&self) -> usize {
        self.lock()
            .iter()
            .filter(|send| matches!(send.state, State::Sending))
            .count()
    }

    fn answer(&self, first: MsgId, answer: Answer) {
        if let Some(send) = self
            .lock()
            .iter_mut()
            .find(|send| send.messages.first().is_some_and(|m| m.id == first))
        {
            send.state = State::Answered(answer);
        }
    }

    fn remove(&self, local_ids: &[MsgId]) {
        self.lock()
            .retain(|send| !send.messages.iter().any(|m| local_ids.contains(&m.id)));
    }
}

impl LiveSession {
    /// Shows `request` in its list and sends it in the background; returns its first message.
    pub(crate) fn queue_section_send(
        &self,
        request: SectionText,
    ) -> Result<HistoryMessage, String> {
        let SectionText {
            place,
            target,
            content,
            reply,
            send_as,
            options,
        } = request;
        let data_peer = to_data_peer(target);
        let entities = self.read_session(|s| ui_text_to_tl_entities(&content.text, s));
        let chunks = self.sends.prepare(data_peer, &content.text.text, &entities);
        let extras = QueuedSendExtras {
            reply_to_msg_id: content.reply_to.map(to_data_msg),
            reply_quote: content.reply_quote.clone(),
            effect_id: options.effect_id.map(|id| id as u64),
            send_as: send_as.map(to_data_peer),
            ..QueuedSendExtras::default()
        };
        let mut messages: Vec<HistoryMessage> = self.read_session(|s| {
            chunks
                .iter()
                .map(|chunk| {
                    let message = local_message(s, data_peer, chunk, &options, &extras);
                    message_to_history_message(s, &message)
                })
                .collect()
        });
        for message in &mut messages {
            put_in_place(message, place, options.schedule_date);
        }
        let Some(first) = messages.first().cloned() else {
            return Err("Cannot send an empty message.".to_owned());
        };
        self.section_sends.lock().push(SectionSend {
            place,
            target,
            messages,
            parts: chunks.iter().map(|c| c.text.clone()).collect(),
            content,
            state: State::Sending,
            cancelled: Vec::new(),
        });
        let locals: Vec<DataMsgId> = chunks.iter().map(|c| c.local_id.msg).collect();
        let answer = self
            .runtime()
            .queue_prepared_send(data_peer, chunks, reply, options);
        self.note_answer(
            first.id,
            async move { Answer::of_text(answer.await, &locals) },
        );
        Ok(first)
    }

    /// Shows `messages` in their list until `answer` comes and returns them as they are shown. The
    /// request behind `answer` is in the lane already.
    pub(crate) fn queue_section_request(
        &self,
        request: SectionRequest,
        answer: impl Future<Output = LaneAnswer> + Send + 'static,
    ) -> Vec<HistoryMessage> {
        let SectionRequest {
            kind,
            place,
            target,
            mut messages,
            random_ids,
            schedule_date,
            suggest,
        } = request;
        for message in &mut messages {
            put_in_place(message, place, schedule_date);
        }
        let first = messages.first().map_or(MsgId(0), |m| m.id);
        if let Some(offer) = &suggest {
            for message in &messages {
                crate::layer233_extras::show_pending_offer(self, target, message.id, offer);
            }
        }
        self.section_sends.lock().push(SectionSend {
            place,
            target,
            messages: messages.clone(),
            parts: Vec::new(),
            content: SentContent {
                not_text: true,
                kind,
                suggest,
                ..SentContent::default()
            },
            state: State::Sending,
            cancelled: Vec::new(),
        });
        let live = self.clone();
        self.note_answer(first, async move {
            let (mut turn, answer) = answer.await;
            turn.come().await;
            let answer = match answer {
                Ok(updates) => Answer {
                    sent: sent_message_ids(&updates, &random_ids),
                    updates: vec![updates],
                    error: None,
                },
                Err(error) => Answer::refused(error),
            };
            if kind == SubmitKind::Poll {
                let local = std::iter::once(to_data_msg(first));
                note_sent_polls(&live, target, local, &answer.sent);
            }
            live.submits.finished(
                turn.number(),
                FinishedSubmit {
                    peer_id: target,
                    msg_id: first,
                    kind,
                    message: None,
                    sent: answer
                        .sent
                        .iter()
                        .flatten()
                        .copied()
                        .map(from_data_msg)
                        .collect(),
                    error: answer.error.clone(),
                },
            );
            answer
        });
        messages
    }

    /// Shows `message`, a copy of a suggested post that gets new terms, and sends `request` for
    /// it. Returns the id of the copy.
    pub(crate) fn queue_section_forward(
        &self,
        place: SendPlace,
        target: PeerId,
        mut message: HistoryMessage,
        content: SentContent,
        request: tl_fns::messages::ForwardMessages,
    ) -> MsgId {
        let id = from_data_msg(self.sends.next_local_id());
        message.id = id;
        message.is_sending = true;
        self.section_sends.lock().push(SectionSend {
            place,
            target,
            messages: vec![message],
            parts: Vec::new(),
            content,
            state: State::Sending,
            cancelled: Vec::new(),
        });
        let random_ids = request.random_id.clone();
        let answer = self.runtime().queue_forward(request);
        self.note_answer(id, async move {
            let updates = match answer.await {
                Ok(updates) => updates,
                Err(error) => return Answer::refused(send_error_text(&error)),
            };
            Answer {
                sent: sent_message_ids(&updates, &random_ids),
                updates: vec![updates],
                error: None,
            }
        });
        id
    }

    fn note_answer(&self, first: MsgId, answer: impl Future<Output = Answer> + Send + 'static) {
        let sends = self.section_sends.clone();
        let bridge = Arc::clone(self.bridge_state());
        bridge.notify_ui();
        self.runtime().tokio_handle().spawn(async move {
            let answer = answer.await;
            sends.answer(first, answer);
            bridge.mark_views_changed();
            bridge.notify_ui();
        });
    }

    /// Moves what the server answered into the caches of the lists.
    pub(crate) fn settle_section_sends(&self) {
        let mut sent = Vec::new();
        let mut refused = Vec::new();
        {
            let mut sends = self.section_sends.lock();
            if !sends.iter().any(|s| matches!(s.state, State::Answered(_))) {
                return;
            }
            for mut send in std::mem::take(&mut *sends) {
                let mut answer = match std::mem::replace(&mut send.state, State::Sending) {
                    State::Answered(answer) => answer,
                    other => {
                        send.state = other;
                        sends.push(send);
                        continue;
                    }
                };
                let (place, target) = (send.place, send.target);
                let suggest = send.content.suggest.clone();
                let cancelled = std::mem::take(&mut send.cancelled);
                let taken = match answer.error.take() {
                    None => send.messages,
                    Some(error) => {
                        let taken = send.take_sent(answer.updates.len());
                        refused.push((target, error.clone()));
                        send.messages.retain(|m| !cancelled.contains(&m.id));
                        for message in &mut send.messages {
                            message.extra.send_failed = true;
                        }
                        send.state = State::Refused(Some(error));
                        sends.push(send);
                        taken
                    }
                };
                sent.push((place, target, suggest, taken, cancelled, answer));
            }
        }
        for (peer, error) in refused {
            self.apply_slowmode_wait_from_error(peer, &error);
        }
        for (place, target, suggest, taken, cancelled, answer) in sent {
            for updates in &answer.updates {
                self.apply_updates_side_caches(updates);
            }
            for (i, pending) in taken.into_iter().enumerate() {
                if cancelled.contains(&pending.id) {
                    continue;
                }
                crate::history_sections::show_sent_in_section(
                    self,
                    SentInSection {
                        place,
                        target,
                        pending,
                        sent_id: answer.sent.get(i).copied().flatten(),
                        updates: &answer.updates,
                        suggest: suggest.as_ref(),
                    },
                );
            }
        }
    }

    /// Adds what is still being sent into `thread` after its messages.
    pub(crate) fn append_pending_of_thread(
        &self,
        thread: ThreadKey,
        messages: &mut Vec<HistoryMessage>,
    ) {
        messages.extend(
            self.section_sends
                .pending(|place, _| place == SendPlace::thread(thread)),
        );
    }

    /// Messages on their way into the scheduled ones of `peer_id`.
    pub(crate) fn pending_scheduled(&self, peer_id: PeerId) -> Vec<HistoryMessage> {
        self.section_sends
            .pending(|place, target| place.scheduled && target == peer_id)
    }

    /// See [`tg_app_core::history::backend::HistoryBackend::refused_sends`].
    pub(crate) fn refused_section_sends(&mut self, open: Option<SendPlace>) -> Vec<RefusedSend> {
        self.settle_section_sends();
        let mut out = Vec::new();
        let mut elsewhere = Vec::new();
        for send in self.section_sends.lock().iter_mut() {
            if send.content.not_text {
                continue;
            }
            let local_ids = send.local_ids();
            let State::Refused(error) = &mut send.state else {
                continue;
            };
            if Some(send.place) == open {
                let content = send.content.clone();
                out.push(RefusedSend {
                    local_ids,
                    text: content.text,
                    reply_to: content.reply_to,
                    reply_quote: content.reply_quote,
                    no_webpage: content.no_webpage,
                    suggest: content.suggest,
                    change_of: content.change_of,
                    error: error.take(),
                });
                continue;
            }
            // Its list is not on screen: the user hears of it all the same.
            if let Some(error) = error.take() {
                self.background_failures
                    .add(BackgroundFailure::Send { error });
            }
            if send.content.change_of.is_none()
                && open.is_none_or(|open| open.thread != send.place.thread)
            {
                elsewhere.push((send.place.thread, local_ids, send.content.clone()));
            }
        }
        if !elsewhere.is_empty() {
            // A list inside Saved Messages has no draft of its own: the text waits for the list.
            let own = self.own_peer();
            for (thread, local_ids, content) in elsewhere {
                if !matches!(thread, ThreadKey::SavedSublist { peer_id, .. } if peer_id == own) {
                    self.refused_to_draft(thread, &local_ids, content);
                }
            }
        }
        out
    }

    /// The application closes: every text without a place in its list becomes a draft, also one
    /// whose request may have reached the server. What is not text is named in `note`.
    pub(crate) fn unsent_sections_to_drafts(&mut self, note: &mut UnsentNote) {
        self.settle_section_sends();
        let own = self.own_peer();
        let left = std::mem::take(&mut *self.section_sends.lock());
        for send in &left {
            let maybe_sent = matches!(send.state, State::Sending);
            let to = (send.target, send.place.scheduled);
            if send.content.not_text {
                self.note_unsent_in_section(
                    note,
                    to,
                    send.content.kind,
                    &send.shown().cloned().collect::<Vec<_>>(),
                    maybe_sent,
                );
            } else if send.content.change_of.is_some() {
                self.note_unsent_terms(note, send.target, maybe_sent);
            }
        }
        let texts = left
            .into_iter()
            .filter(|send| send.content.change_of.is_none() && !send.content.not_text)
            .map(|send| {
                // A list inside Saved Messages has no draft on the server: the chat itself has.
                let thread = match send.place.thread {
                    ThreadKey::SavedSublist { peer_id, .. } if peer_id == own => {
                        ThreadKey::Main(own)
                    }
                    thread => thread,
                };
                Unsent {
                    maybe_sent: matches!(send.state, State::Sending),
                    draft: section_draft(send.content),
                    thread,
                }
            })
            .collect();
        self.texts_before_drafts(texts);
    }

    fn refused_to_draft(&mut self, thread: ThreadKey, local_ids: &[MsgId], content: SentContent) {
        if self.load_rich_draft_live(thread).is_some() {
            return;
        }
        self.save_rich_draft_live(thread, Some(section_draft(content)));
        self.section_sends.remove(local_ids);
    }

    /// Takes messages that were not sent out of their list.
    pub(crate) fn discard_section_send(&self, local_ids: &[MsgId]) {
        self.section_sends.remove(local_ids);
        self.bridge_state().notify_ui();
    }

    fn own_peer(&self) -> PeerId {
        self.read_session(|s| from_data_peer(s.self_peer_id()))
    }
}

fn section_draft(content: SentContent) -> RichThreadDraft {
    RichThreadDraft {
        text: content.text,
        reply_to: content.reply_to,
        reply_quote: content.reply_quote,
        no_webpage: content.no_webpage,
        suggest: content.suggest,
        ..RichThreadDraft::default()
    }
}

/// `text` without `parts`, the pieces of it that were sent, which are its beginning.
fn rest_of(text: &TextWithEntities, parts: &[String]) -> TextWithEntities {
    let mut end = 0;
    for part in parts {
        match text.text[end..].find(part.as_str()) {
            Some(at) => end += at + part.len(),
            // Not a piece of this text: better too much than too little.
            None => return text.clone(),
        }
    }
    let rest = text.text[end..].trim_start();
    let cut = text.text[..text.text.len() - rest.len()]
        .encode_utf16()
        .count();
    let cut = i32::try_from(cut).unwrap_or(i32::MAX);
    let entities = text
        .entities
        .iter()
        .filter(|e| e.end() > cut)
        .map(|e| {
            let start = e.offset().max(cut);
            EntityInText::with_data(e.entity_type(), start - cut, e.end() - start, e.data())
        })
        .collect();
    TextWithEntities::with_entities(rest, entities)
}

/// Marks a pending message as one of `place`.
fn put_in_place(message: &mut HistoryMessage, place: SendPlace, schedule_date: Option<i32>) {
    match place.thread {
        ThreadKey::Topic { topic_root_id, .. } => {
            message.extra.thread_id = Some(topic_root_id);
        }
        ThreadKey::Replies { root_msg_id, .. } => {
            message.extra.thread_id = Some(root_msg_id);
        }
        ThreadKey::SavedSublist {
            sublist_peer_id, ..
        } => message.extra.saved_from_peer = Some(sublist_peer_id),
        ThreadKey::Main(_) => {}
    }
    if let Some(date) = schedule_date {
        message.date_unix = date;
        message.extra.scheduled_date = Some(date);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_text::EntityType;

    #[test]
    fn the_rest_of_a_text_keeps_its_formatting() {
        let text = TextWithEntities::with_entities(
            "😀 first part\nsecond part",
            vec![
                EntityInText::new(EntityType::Bold, 3, 5),
                EntityInText::new(EntityType::Italic, 9, 11),
            ],
        );
        let rest = rest_of(&text, &["😀 first part".to_owned()]);
        assert_eq!(rest.text, "second part");
        assert_eq!(
            rest.entities,
            vec![EntityInText::new(EntityType::Italic, 0, 6)]
        );
        assert_eq!(rest_of(&text, &[]), text);
        assert_eq!(rest_of(&text, &["another text".to_owned()]), text);
    }
}
