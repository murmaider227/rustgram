//! Edits that do not hold up the window: the request enters the runtime's send / edit / delete
//! lane, and the view hears later how it ended.
//!
//! A text stays in the field, in edit mode, until the server has it
//! (`HistoryWidget::saveEditMessage`, `_saveEditMsgRequestId`). An edited Article shows at once and
//! gets its old content back when the server refuses (`ArticleSession::restoreEditedItem`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tg_data::{
    FullMsgId as DataFullMsgId, MediaWebPageFlags, Message, MessageContent, MessageFlags,
    MessageMedia,
};
use tg_text::{EntityType, TextParseFlags, TextWithEntities, parse_entities};
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};
use tokio::sync::watch;

use tg_app_core::history::backend::HistoryMessage;
use tg_app_core::history::pending_sends::{FinishedSubmit, SubmitKind};
use tg_app_core::stand_in::types::{MsgId, PeerId};

use crate::answer_order::{Turn, Turns};
use crate::convert::{
    data_text_to_ui_text, from_data_msg, message_to_history_message, now_unix_i32, to_data_msg,
    to_data_peer, ui_text_to_data_text, ui_text_to_tl_entities,
};
use crate::rich_message::ArticleContent;
use crate::session::{LiveSession, updates_contain_edit_for};

/// What an edit changes.
pub(crate) enum Edit {
    Text(TextWithEntities),
    /// The new caption of a message with media.
    Caption(TextWithEntities),
    /// The new time of a scheduled message, or of all parts of a scheduled album.
    Reschedule(i32, Vec<MsgId>),
    /// "Send now" of a scheduled message, or of all parts of a scheduled album.
    SendNow(Vec<MsgId>),
    Article(Box<ArticleEdit>),
}

impl Edit {
    const fn kind(&self) -> SubmitKind {
        match self {
            Self::Text(_) => SubmitKind::Edit,
            Self::Article(_) => SubmitKind::Article,
            Self::Caption(_) => SubmitKind::Caption,
            Self::Reschedule(..) => SubmitKind::Reschedule,
            Self::SendNow(_) => SubmitKind::SendNow,
        }
    }
}

/// The content of an edited Article: shown at once, and what the server has, for a refusal.
pub(crate) struct ArticleEdit {
    pub new: ArticleContent,
    pub old: Option<ArticleContent>,
}

/// What the server said to an edit, with the turn of the answer.
type EditAnswer = (Turn, Result<Option<tl_enums::Updates>, String>);

/// One edit, from the moment it is queued until the view has seen its answer.
struct Queued {
    number: u64,
    peer_id: PeerId,
    msg_id: MsgId,
    edit: Edit,
    /// `None` while the server was not heard.
    result: Option<Result<Option<tl_enums::Updates>, String>>,
    /// The turn of the answer.
    turn: u64,
    /// It is not in the lane yet: a file goes up first.
    waits: bool,
    /// Set together with `result`.
    done: watch::Sender<bool>,
}

#[derive(Default)]
struct Edits {
    /// In the order they were made.
    queue: VecDeque<Queued>,
    last_number: u64,
}

/// A chat and a message in it.
type ShownId = (PeerId, MsgId);

/// Edits under way and answers the view has not seen yet.
#[derive(Clone, Default)]
pub(crate) struct Submits {
    edits: Arc<Mutex<Edits>>,
    /// With the turn of each answer.
    finished: Arc<Mutex<Vec<(u64, FinishedSubmit)>>>,
    /// The order in which the answers of the lane are taken.
    pub(crate) turns: Turns,
    /// Scheduled messages the server was asked to send now or to move.
    scheduled_in_work: Arc<Mutex<HashSet<(PeerId, MsgId)>>>,
    /// Scheduled messages the server was asked to delete.
    scheduled_deleted: Arc<Mutex<HashSet<(PeerId, MsgId)>>>,
    /// Edited messages of the basic group a supergroup was -> what the view calls them.
    shown_as: Arc<Mutex<HashMap<ShownId, ShownId>>>,
}

fn lock_edits(edits: &Mutex<Edits>) -> MutexGuard<'_, Edits> {
    edits.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Submits {
    /// What the server has for an Article whose earlier edits are still under way.
    pub(crate) fn confirmed(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
    ) -> Option<Option<ArticleContent>> {
        lock_edits(&self.edits)
            .queue
            .iter()
            .filter(|q| (q.peer_id, q.msg_id) == (peer_id, msg_id))
            .find_map(|q| match &q.edit {
                Edit::Article(edit) => Some(edit.old.clone()),
                _ => None,
            })
    }

    /// Whether the server has not answered a change yet.
    pub(crate) fn are_waiting(&self) -> bool {
        let edits = lock_edits(&self.edits);
        edits.queue.iter().any(|q| q.result.is_none())
    }

    /// What is lost when the application closes now: the chat, the change, and whether the server
    /// may have it. The text of an edit is still in its field.
    pub(crate) fn unsaved_at_exit(&self) -> Vec<(PeerId, String, bool)> {
        lock_edits(&self.edits)
            .queue
            .iter()
            .filter(|q| !matches!(q.result, Some(Ok(_))))
            .filter_map(|q| {
                let what = match &q.edit {
                    Edit::Text(_) => return None,
                    Edit::Caption(text) => format!("New caption “{}”", text.text.trim()),
                    Edit::Reschedule(..) => "New time of a scheduled message".to_owned(),
                    Edit::SendNow(_) => "“Send now” of a scheduled message".to_owned(),
                    Edit::Article(edit) => {
                        format!("Changes of the Article “{}”", edit.new.summary().trim())
                    }
                };
                Some((q.peer_id, what, q.result.is_none()))
            })
            .collect()
    }

    /// Ends when the last change of this message that waits for a file is over. A change made after
    /// it must reach the server after it.
    fn after_uploads(&self, peer_id: PeerId, msg_id: MsgId) -> Option<watch::Receiver<bool>> {
        lock_edits(&self.edits)
            .queue
            .iter()
            .rev()
            .find(|q| (q.peer_id, q.msg_id) == (peer_id, msg_id) && q.waits && q.result.is_none())
            .map(|q| q.done.subscribe())
    }

    /// The next change with an answer. The answers for one message keep the order of its changes;
    /// those of other messages do not wait for them. Accepted content of an Article is what a later
    /// refusal goes back to.
    fn next_answered(&self) -> Option<(Queued, Option<ArticleContent>)> {
        let mut edits = lock_edits(&self.edits);
        let mut waiting = HashSet::new();
        let index = edits.queue.iter().position(|q| {
            let first = !waiting.contains(&(q.peer_id, q.msg_id));
            waiting.insert((q.peer_id, q.msg_id));
            first && q.result.is_some()
        })?;
        let answered = edits.queue.remove(index)?;
        let mut shown_later = None;
        if let Edit::Article(done) = &answered.edit {
            let accepted = matches!(answered.result, Some(Ok(_)));
            for later in &mut edits.queue {
                if (later.peer_id, later.msg_id) == (answered.peer_id, answered.msg_id)
                    && let Edit::Article(edit) = &mut later.edit
                {
                    if accepted {
                        edit.old = Some(done.new.clone());
                    }
                    shown_later = Some(edit.new.clone());
                }
            }
        }
        Some((answered, shown_later))
    }

    /// The view hears of `finished` when it asks next, in the order of the turns.
    pub(crate) fn finished(&self, turn: u64, finished: FinishedSubmit) {
        self.finished
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((turn, finished));
    }

    /// Whether the server was asked to send this scheduled message now or to move it.
    pub(crate) fn is_scheduled_in_work(&self, peer_id: PeerId, msg_id: MsgId) -> bool {
        self.scheduled_in_work
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&(peer_id, msg_id))
    }

    /// Whether this scheduled message was deleted here and the server has not answered.
    pub(crate) fn is_scheduled_deleted(&self, peer_id: PeerId, msg_id: MsgId) -> bool {
        self.scheduled_deleted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&(peer_id, msg_id))
    }

    /// Hides scheduled messages, or shows them again.
    pub(crate) fn hide_scheduled(&self, peer_id: PeerId, msg_ids: &[MsgId], hidden: bool) {
        let mut deleted = self
            .scheduled_deleted
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for &id in msg_ids {
            if hidden {
                deleted.insert((peer_id, id));
            } else {
                deleted.remove(&(peer_id, id));
            }
        }
    }

    /// Notes the start of such work; `false` when there is some already.
    fn begin_scheduled_work(&self, peer_id: PeerId, msg_id: MsgId) -> bool {
        self.scheduled_in_work
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((peer_id, msg_id))
    }

    fn end_scheduled_work(&self, peer_id: PeerId, msg_id: MsgId) {
        self.scheduled_in_work
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(peer_id, msg_id));
    }
}

/// The addresses in `text`, written out or behind words.
fn links_of(text: &TextWithEntities) -> Vec<String> {
    let parsed = parse_entities(&text.text, TextParseFlags::LINKS);
    let written = parsed.entities.iter().filter_map(|entity| {
        let is_link = entity.entity_type() == EntityType::Url;
        let end = entity.offset() + entity.length();
        let from = usize::try_from(entity.offset()).ok().filter(|_| is_link)?;
        let from = tg_text::utf16_to_utf8_offset(&text.text, from)?;
        let to = tg_text::utf16_to_utf8_offset(&text.text, usize::try_from(end).ok()?)?;
        Some(text.text[from..to].to_owned())
    });
    let hidden = text.entities.iter();
    let hidden = hidden.filter(|entity| entity.entity_type() == EntityType::CustomUrl);
    written
        .chain(hidden.map(|entity| entity.data().to_owned()))
        .collect()
}

/// An edit of the words leaves the link preview of `message` as its sender chose it
/// (`WebPageDraft::FromItem`): `no_webpage`, `invert_media` and the page with its size.
fn page_of_edit(
    message: &Message,
    text: &TextWithEntities,
) -> (bool, bool, Option<tl_types::InputMediaWebPage>) {
    let old = message.text().map(data_text_to_ui_text);
    let old = old.as_ref().map(links_of).unwrap_or_default();
    let MessageContent::Regular { media, .. } = &message.content else {
        return Default::default();
    };
    match media {
        // There was a link and no preview.
        MessageMedia::Empty => (!old.is_empty(), false, None),
        MessageMedia::WebPage(page) => {
            let above = message.flags.contains(MessageFlags::INVERT_MEDIA);
            let large = page.flags.contains(MediaWebPageFlags::FORCE_LARGE_MEDIA);
            let small = page.flags.contains(MediaWebPageFlags::FORCE_SMALL_MEDIA);
            let is_chosen = large || small || page.flags.contains(MediaWebPageFlags::MANUAL);
            // A new link has a page of its own.
            let is_same = !page.url.is_empty() && old == links_of(text);
            let page = (is_chosen && is_same).then(|| tl_types::InputMediaWebPage {
                force_large_media: large,
                force_small_media: small,
                optional: true,
                url: page.url.clone(),
            });
            (false, above, page)
        }
        _ => Default::default(),
    }
}

impl LiveSession {
    /// The answer to an edit of `home` names it `shown`, as the view did when it asked.
    pub(crate) fn answer_as(&self, home: ShownId, shown: ShownId) {
        if home != shown {
            let shown_as = self.submits.shown_as.lock();
            let mut shown_as = shown_as.unwrap_or_else(PoisonError::into_inner);
            shown_as.insert(home, shown);
        }
    }

    /// `finished` with the ids the view asked with ([`Self::answer_as`]).
    fn named_as_shown(&self, mut finished: FinishedSubmit) -> FinishedSubmit {
        let shown_as = self.submits.shown_as.lock();
        let shown_as = shown_as.unwrap_or_else(PoisonError::into_inner);
        if let Some(&(peer_id, msg_id)) = shown_as.get(&(finished.peer_id, finished.msg_id)) {
            let message = finished.message.take();
            finished.message = message.map(|m| Box::new(self.as_asked(peer_id, msg_id, *m)));
            (finished.peer_id, finished.msg_id) = (peer_id, msg_id);
        }
        finished
    }

    pub(crate) fn edit_text_request(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        text: &TextWithEntities,
    ) -> Result<tl_fns::messages::EditMessage, String> {
        let Some(peer) = self.input_peer(peer_id) else {
            return Err("Peer not found in session.".to_owned());
        };
        let entities = self.read_session(|s| ui_text_to_tl_entities(text, s));
        let id = DataFullMsgId::new(to_data_peer(peer_id), to_data_msg(msg_id));
        let page = self.read_session(|s| s.message(id).map(|m| page_of_edit(&m.as_sent(), text)));
        let (no_webpage, invert_media, media) = page.unwrap_or_default();
        Ok(tl_fns::messages::EditMessage {
            no_webpage,
            invert_media,
            peer,
            id: msg_id.0,
            message: Some(text.text.clone()),
            media: media.map(tl_enums::InputMedia::WebPage),
            reply_markup: None,
            entities: (!entities.is_empty()).then_some(entities),
            schedule_date: None,
            schedule_repeat_period: None,
            quick_reply_shortcut_id: None,
            rich_message: None,
        })
    }

    /// Puts an edit the server took into the session and returns the message.
    pub(crate) fn show_edited_text(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        text: &TextWithEntities,
        updates: Option<&tl_enums::Updates>,
    ) -> Option<HistoryMessage> {
        let id = DataFullMsgId::new(to_data_peer(peer_id), to_data_msg(msg_id));
        if let Some(updates) = updates {
            self.apply_updates_side_caches(updates);
            if !updates_contain_edit_for(updates, id.msg) {
                let new_text = ui_text_to_data_text(text);
                self.write_session(|s| {
                    if let Some(m) = s.message_mut(id) {
                        m.set_sent_text(new_text);
                        m.edit_date = Some(now_unix_i32());
                    }
                });
            }
        }
        self.bridge_state().notify_ui();
        self.read_session(|s| s.message(id).map(|m| message_to_history_message(s, m)))
    }

    /// Sends the edit of a text in the background.
    pub(crate) fn queue_text_edit(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        text: TextWithEntities,
    ) -> Result<(), String> {
        let request = self.edit_text_request(peer_id, msg_id, &text)?;
        self.queue_edit(peer_id, msg_id, request, Edit::Text(text));
        Ok(())
    }

    pub(crate) fn queue_edit(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        request: tl_fns::messages::EditMessage,
        edit: Edit,
    ) {
        if self.submits.after_uploads(peer_id, msg_id).is_some() {
            // The one before still waits for its file: the later change must not overtake it.
            self.queue_edit_when_ready(peer_id, msg_id, edit, async move { Ok(request) });
            return;
        }
        let (turn, answer) = self
            .submits
            .turns
            .enter(|| self.runtime().queue_edit(request));
        self.note_edit(peer_id, msg_id, edit, async move {
            (turn, answer.await.map_err(|e| e.to_string()))
        });
    }

    /// Waits for the answer to a change of a message in the background.
    pub(crate) fn note_edit(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        edit: Edit,
        answer: impl Future<Output = EditAnswer> + Send + 'static,
    ) {
        self.note_change(peer_id, msg_id, edit, false, answer);
    }

    /// Like [`Self::queue_edit`] for a request that is not ready yet, because a file goes up first.
    /// It enters the lane after the earlier changes of the message.
    pub(crate) fn queue_edit_when_ready(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        edit: Edit,
        request: impl Future<Output = Result<tl_fns::messages::EditMessage, String>> + Send + 'static,
    ) {
        let earlier = self.submits.after_uploads(peer_id, msg_id);
        let runtime = Arc::clone(self.runtime());
        let turns = self.submits.turns.clone();
        self.note_change(peer_id, msg_id, edit, true, async move {
            let request = match request.await {
                Ok(request) => request,
                Err(error) => return (turns.outside(), Err(error)),
            };
            if let Some(mut earlier) = earlier {
                // An error means that the earlier change is gone, with its answer.
                let _ = earlier.wait_for(|done| *done).await;
            }
            let (turn, answer) = turns.enter(|| runtime.queue_edit(request));
            (turn, answer.await.map_err(|e| e.to_string()))
        });
    }

    fn note_change(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        edit: Edit,
        waits: bool,
        answer: impl Future<Output = EditAnswer> + Send + 'static,
    ) {
        let number = {
            let mut edits = lock_edits(&self.submits.edits);
            edits.last_number += 1;
            let number = edits.last_number;
            edits.queue.push_back(Queued {
                number,
                peer_id,
                msg_id,
                edit,
                result: None,
                turn: 0,
                waits,
                done: watch::Sender::new(false),
            });
            number
        };
        let edits = Arc::clone(&self.submits.edits);
        let bridge = Arc::clone(self.bridge_state());
        self.runtime().tokio_handle().spawn(async move {
            let (mut turn, result) = answer.await;
            turn.come().await;
            if let Some(queued) = lock_edits(&edits)
                .queue
                .iter_mut()
                .find(|q| q.number == number)
            {
                queued.result = Some(result);
                queued.turn = turn.number();
                queued.done.send_replace(true);
            }
            drop(turn);
            bridge.mark_views_changed();
            bridge.notify_ui();
        });
    }

    /// Asks the server to change or to send a scheduled message; it shows as being sent until the
    /// answer comes. `false` when it is busy with one already: nothing is asked twice.
    pub(crate) fn queue_scheduled_work(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        edit: Edit,
        ask: impl FnOnce(&Self, Edit),
    ) -> bool {
        let free = self.submits.begin_scheduled_work(peer_id, msg_id);
        if free {
            if let Edit::SendNow(ids) | Edit::Reschedule(_, ids) = &edit {
                for id in ids {
                    self.submits.begin_scheduled_work(peer_id, *id);
                }
            }
            ask(self, edit);
            self.bridge_state().mark_views_changed();
            self.bridge_state().notify_ui();
        }
        free
    }

    /// See [`tg_app_core::history::backend::HistoryBackend::take_finished_submits`].
    pub(crate) fn finished_submits(&self) -> Vec<FinishedSubmit> {
        // An answer that comes from now on waits for the next call: one before it could be missing.
        let ended = self.submits.turns.ended();
        self.settle_edits();
        let mut waiting = self
            .submits
            .finished
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut finished = std::mem::take(&mut *waiting);
        finished.sort_by_key(|(turn, _)| *turn);
        let ready = finished.partition_point(|(turn, _)| *turn <= ended);
        *waiting = finished.split_off(ready);
        let finished = finished.into_iter().map(|(_, submit)| submit);
        finished.map(|submit| self.named_as_shown(submit)).collect()
    }

    /// Puts what the server answered to edits into the session and the lists.
    pub(crate) fn settle_edits(&self) {
        while let Some((answered, shown_later)) = self.submits.next_answered() {
            let turn = answered.turn;
            let finished = self.settle_edit(answered, shown_later);
            self.submits.finished(turn, finished);
        }
    }

    fn settle_edit(&self, answered: Queued, shown_later: Option<ArticleContent>) -> FinishedSubmit {
        let Queued {
            peer_id,
            msg_id,
            edit,
            result,
            ..
        } = answered;
        let kind = edit.kind();
        if matches!(kind, SubmitKind::Reschedule | SubmitKind::SendNow) {
            self.submits.end_scheduled_work(peer_id, msg_id);
        }
        if let Edit::SendNow(ids) | Edit::Reschedule(_, ids) = &edit {
            for id in ids {
                self.submits.end_scheduled_work(peer_id, *id);
            }
        }
        let mut sent = Vec::new();
        let (message, error) = match (edit, result.unwrap_or(Ok(None))) {
            (Edit::Text(text) | Edit::Caption(text), Ok(updates)) => (
                self.show_edited_text(peer_id, msg_id, &text, updates.as_ref()),
                None,
            ),
            (Edit::Reschedule(date, ids), Ok(updates)) => {
                if let Some(updates) = &updates {
                    self.apply_updates_side_caches(updates);
                }
                (self.show_rescheduled(peer_id, msg_id, &ids, date), None)
            }
            (Edit::SendNow(ids), Ok(updates)) => {
                if let Some(updates) = &updates {
                    self.apply_updates_side_caches(updates);
                    sent = crate::session::extract_message_ids_from_updates(updates)
                        .into_iter()
                        .map(from_data_msg)
                        .collect();
                }
                self.forget_scheduled(peer_id, &ids);
                (None, None)
            }
            (Edit::Article(edit), Ok(updates)) => {
                if let Some(updates) = &updates {
                    self.apply_updates_side_caches(updates);
                }
                // A later edit stays on screen until it has its own answer.
                let shown = shown_later.unwrap_or(edit.new);
                (self.show_article(peer_id, msg_id, shown), None)
            }
            (Edit::Article(edit), Err(error)) => (
                shown_later
                    .or(edit.old)
                    .and_then(|shown| self.show_article(peer_id, msg_id, shown)),
                Some(error),
            ),
            (_, Err(error)) => (None, Some(error)),
        };
        FinishedSubmit {
            peer_id,
            msg_id,
            kind,
            message: message.map(Box::new),
            sent,
            error,
        }
    }
}
