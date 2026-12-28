//! Text sends that show the pending message at once (TGB-2931).
//!
//! tdesktop creates the local message on the UI thread and only then sends it
//! (`ApiWrap::sendMessage`, `apiwrap.cpp:4866-4995`): the bubble with the clock is there before
//! any reply arrives, and the server reply later swaps in the server id
//! (`Data::Session::itemIdChanged`). The live backend does the same:
//!
//! 1. The UI prepares the chunks with its own [`MessageSender`], whose local ids start at
//!    [`UI_FIRST_LOCAL_INDEX`] so they never collide with the runtime's own.
//! 2. It stores each chunk's local message in the session and registers its random id (one
//!    short write, no network), so an `updateMessageID` that arrives first still merges into it.
//! 3. It queues the send with [`SessionRuntime::queue_prepared_send`]: the command enters the
//!    runtime's send / edit / delete lane before the call returns, so sends keep their order.
//! 4. A task waits for the reply and records a [`SendResolution`]; the next history drain turns
//!    it into [`HistoryLiveUpdate::LocalMessageSent`] / [`HistoryLiveUpdate::LocalMessageFailed`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tg_api::convert::entities_from_tl_for_text;
use tg_api::messaging::{MessageSender, PreparedTextChunk};
use tg_api::{PendingMessageState, SendMessageErrorKind, SendMessageOutcome, SendOptions};
use tg_data::{
    EffectId, FullMsgId as DataFullMsgId, Message, MessageFlags, MsgId as DataMsgId,
    PeerId as DataPeerId, ReplyInfo, Session,
};
use tg_session::SessionError;
use tg_tl::enums as tl_enums;
use tokio::sync::oneshot;

use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
use tg_app_core::history::backend::{HistoryLiveUpdate, HistoryMedia, HistoryMessage};
use tg_app_core::history::sections_model::{ReplyQuote, ThreadKey};

use crate::article_saves::Article;
use crate::convert::{
    from_data_msg, from_data_peer, message_to_history_message, now_unix_i32, to_data_msg,
};
use crate::exit_drafts::draft_of;

/// First client index of the local ids the UI allocates. The runtime's own sender counts from
/// 0; both stay below `MsgId::LOCAL_COUNT`, so every local id has a UI id.
pub const UI_FIRST_LOCAL_INDEX: i32 = 1 << 29;

/// A finished background send, waiting for the next history drain.
#[derive(Debug, Clone)]
pub(crate) struct SendResolution {
    /// Chat the message was sent to.
    pub peer: DataPeerId,
    /// Local ids of the chunks, in send order.
    pub local_ids: Vec<DataMsgId>,
    /// The runtime's answer.
    pub outcome: Result<SendMessageOutcome, String>,
    /// Server id of each chunk (`None` when it is not known).
    pub sent_ids: Vec<Option<DataMsgId>>,
    /// Effect the user picked, kept on the sent message when the server does not echo it.
    pub effect_id: Option<u64>,
    /// Message to show for each sent chunk when the session does not hold the server message
    /// (media sends only; empty for text).
    pub fallback: Vec<Option<HistoryMessage>>,
    /// The user cancelled the send: the local message goes without an error.
    pub cancelled: bool,
    /// An Article: the view that sent it shows the error and gives it back in the editor.
    pub article: bool,
    /// The view hears how it ended from [`crate::background_edits::Submits`]; a refused message
    /// stays in the chat and holds no text to give back.
    pub reported: bool,
}

/// What the caller asks for besides the text.
#[derive(Debug, Default)]
pub(crate) struct QueuedSendExtras {
    /// Reply target (same chat).
    pub reply_to_msg_id: Option<DataMsgId>,
    /// Quoted part of the reply target.
    pub reply_quote: Option<ReplyQuote>,
    /// Effect id for the local message and the resolution.
    pub effect_id: Option<u64>,
    /// Peer the message is sent as, when that is not the user.
    pub send_as: Option<DataPeerId>,
    /// The message is an Article.
    pub article: bool,
}

/// Shared state of the optimistic sends of one session (cloned with the `LiveSession`).
#[derive(Clone)]
pub(crate) struct OptimisticSends {
    sender: Arc<Mutex<MessageSender>>,
    resolved: Arc<Mutex<Vec<SendResolution>>>,
    /// What the pending bubble of a local media message shows (the session's local message
    /// holds only the caption) (TGB-3033).
    local_media: Arc<Mutex<HashMap<DataFullMsgId, HistoryMedia>>>,
    /// Media sends whose upload or `messages.sendMedia` is still running.
    media_in_flight: Arc<std::sync::atomic::AtomicUsize>,
    /// The Articles being sent or refused, to make drafts of them.
    articles: Arc<Mutex<HashMap<DataFullMsgId, Article>>>,
    /// Sends without an answer, except files.
    texts_in_flight: Arc<std::sync::atomic::AtomicUsize>,
    /// Ends when the last media send queued so far has finished: the next one starts after
    /// it (TGB-3168).
    media_queue_tail: Arc<Mutex<Option<oneshot::Receiver<()>>>>,
}

impl Default for OptimisticSends {
    fn default() -> Self {
        Self {
            sender: Arc::new(Mutex::new(
                MessageSender::default().with_first_local_index(UI_FIRST_LOCAL_INDEX),
            )),
            resolved: Arc::new(Mutex::new(Vec::new())),
            local_media: Arc::new(Mutex::new(HashMap::new())),
            media_in_flight: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            articles: Arc::new(Mutex::new(HashMap::new())),
            texts_in_flight: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            media_queue_tail: Arc::new(Mutex::new(None)),
        }
    }
}

/// Counts one send until it is dropped.
pub(crate) struct TextInFlight(Arc<std::sync::atomic::AtomicUsize>);

impl TextInFlight {
    fn new(count: &Arc<std::sync::atomic::AtomicUsize>) -> Self {
        count.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Self(Arc::clone(count))
    }
}

impl Drop for TextInFlight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// The text of a failed send with the server's error name in it, which the views and the slow
/// mode look for ([`tg_api::RpcError::find_in_text`]).
pub(crate) fn send_error_text(error: &SessionError) -> String {
    let (SessionError::SendMessage(kind) | SessionError::SendMessagePartly { kind, .. }) = error
    else {
        return error.to_string();
    };
    let (code, name) = match kind {
        SendMessageErrorKind::MessageEmpty => (400, "MESSAGE_EMPTY".to_owned()),
        SendMessageErrorKind::PeerFlood => (400, "PEER_FLOOD".to_owned()),
        SendMessageErrorKind::UserBannedInChannel => (400, "USER_BANNED_IN_CHANNEL".to_owned()),
        SendMessageErrorKind::SlowmodeWait { seconds } => (420, format!("SLOWMODE_WAIT_{seconds}")),
        SendMessageErrorKind::ScheduleStatusPrivate => (400, "SCHEDULE_STATUS_PRIVATE".to_owned()),
        SendMessageErrorKind::ChatForwardsRestricted => {
            (400, "CHAT_FORWARDS_RESTRICTED".to_owned())
        }
        SendMessageErrorKind::PremiumAccountRequired => {
            (403, "PREMIUM_ACCOUNT_REQUIRED".to_owned())
        }
        SendMessageErrorKind::ScheduleTooMuch => (400, "SCHEDULE_TOO_MUCH".to_owned()),
        SendMessageErrorKind::PaymentRequired { stars } => {
            (403, format!("ALLOW_PAYMENT_REQUIRED_{stars}"))
        }
        SendMessageErrorKind::TopicClosed => (400, "TOPIC_CLOSED".to_owned()),
        SendMessageErrorKind::FloodWait { seconds } => (420, format!("FLOOD_WAIT_{seconds}")),
        SendMessageErrorKind::Other(name) => {
            let is_name = !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
            if !is_name {
                return name.clone();
            }
            (400, name.clone())
        }
    };
    format!("RPC error {code}: {name}")
}

impl OptimisticSends {
    /// Splits `text` into chunks with fresh local ids and random ids.
    pub(crate) fn prepare(
        &self,
        peer: DataPeerId,
        text: &str,
        entities: &[tl_enums::MessageEntity],
    ) -> Vec<PreparedTextChunk> {
        self.sender
            .lock()
            .map(|mut s| s.prepare_text_chunks(peer, text, entities))
            .unwrap_or_default()
    }

    /// The one part an Article, or a message with media, is sent in.
    pub(crate) fn prepare_textless(&self, peer: DataPeerId) -> PreparedTextChunk {
        self.sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .prepare_textless_chunk(peer)
    }

    /// A fresh local message id from the UI's range.
    pub(crate) fn next_local_id(&self) -> DataMsgId {
        self.sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .next_local_msg_id()
    }

    /// Counts a media send that starts running in the background and gives it the next place
    /// in the media queue; dropping the guard ends it and lets the next one run.
    ///
    /// tdesktop's `Uploader` finishes files in queue order (`maybeFinishFront`) and each
    /// `messages.sendMedia` goes `afterRequest` the previous send of the chat, so files sent
    /// one after another arrive in that order. Here each send waits for the one queued before
    /// it ([`MediaSendGuard::previous`]); the upload of the next file starts after that.
    pub(crate) fn begin_media_send(&self) -> MediaSendGuard {
        self.media_in_flight
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let (done, tail) = oneshot::channel();
        let previous = self
            .media_queue_tail
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .replace(tail);
        MediaSendGuard {
            in_flight: Arc::clone(&self.media_in_flight),
            previous,
            _done: done,
        }
    }

    /// Media sends still running in the background.
    pub(crate) fn media_sends_in_flight(&self) -> usize {
        self.media_in_flight
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Records a finished background send for the next history drain.
    pub(crate) fn push_resolution(&self, resolution: SendResolution) {
        self.resolved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(resolution);
    }

    /// Remembers the media the pending bubble of `local` shows.
    pub(crate) fn set_local_media(&self, local: DataFullMsgId, media: HistoryMedia) {
        self.local_media
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(local, media);
    }

    fn articles(&self) -> std::sync::MutexGuard<'_, HashMap<DataFullMsgId, Article>> {
        self.articles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Remembers the Article `local` is sending.
    pub(crate) fn set_article(&self, local: DataFullMsgId, article: Article) {
        self.articles().insert(local, article);
    }

    pub(crate) fn is_article(&self, local: DataFullMsgId) -> bool {
        self.articles().contains_key(&local)
    }

    /// Forgets the Article of `local` (it was sent, or its local message is gone).
    pub(crate) fn take_article(&self, local: DataFullMsgId) -> Option<Article> {
        self.articles().remove(&local)
    }

    /// Counts a send without typed text among those the exit waits for, until it is dropped.
    pub(crate) fn begin_text_send(&self) -> TextInFlight {
        TextInFlight::new(&self.texts_in_flight)
    }

    /// Sends into the chats themselves still without an answer, except files.
    pub(crate) fn texts_in_flight(&self) -> usize {
        self.texts_in_flight
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Whether `local` is a media message (its caption is not a text to give back).
    pub(crate) fn is_local_media(&self, local: DataFullMsgId) -> bool {
        self.local_media
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(&local)
    }

    /// Forgets the media of `local` (its local message is gone).
    pub(crate) fn take_local_media(&self, local: DataFullMsgId) -> Option<HistoryMedia> {
        self.local_media
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&local)
    }

    /// Gives the local media messages of `peer` in `messages` the media they are sending.
    /// `messages` may be in any order (a history slice, or the messages a drain reports).
    pub(crate) fn attach_local_media(&self, peer: DataPeerId, messages: &mut [HistoryMessage]) {
        let media = self
            .local_media
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if media.is_empty() {
            return;
        }
        for message in messages.iter_mut() {
            let id = to_data_msg(message.id);
            if !id.is_client() {
                continue;
            }
            if message.media.is_none()
                && let Some(shown) = media.get(&DataFullMsgId::new(peer, id))
            {
                message.media = Some(shown.clone());
            }
        }
    }

    /// The refused sends no view has taken yet.
    pub(crate) fn failed(&self) -> Vec<SendResolution> {
        self.resolved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|r| r.outcome.is_err() && !r.article && !r.reported)
            .cloned()
            .collect()
    }

    /// Takes every resolution recorded so far.
    pub(crate) fn take_resolved(&self) -> Vec<SendResolution> {
        self.resolved
            .lock()
            .map(|mut r| std::mem::take(&mut *r))
            .unwrap_or_default()
    }

    /// Queues `chunks` (local messages already stored) and records the outcome when the
    /// runtime answers. Never waits.
    pub(crate) fn queue(
        &self,
        live: &crate::LiveSession,
        peer: DataPeerId,
        chunks: Vec<PreparedTextChunk>,
        reply_to: Option<tl_enums::InputReplyTo>,
        options: SendOptions,
        extras: &QueuedSendExtras,
    ) {
        let local_ids: Vec<DataMsgId> = chunks.iter().map(|c| c.local_id.msg).collect();
        let random_ids: Vec<i64> = chunks.iter().map(|c| c.random_id).collect();
        let reply_to = live.reply_at_home(peer, reply_to);
        let runtime = &live.runtime;
        let bridge = live.bridge.state();
        let turns = &live.submits.turns;
        let (mut turn, reply) =
            turns.enter(|| runtime.queue_prepared_send(peer, chunks, reply_to, options));
        let session = Arc::clone(runtime.session());
        let resolved = Arc::clone(&self.resolved);
        let bridge = Arc::clone(bridge);
        let effect_id = extras.effect_id;
        let article = extras.article;
        let in_flight = TextInFlight::new(&self.texts_in_flight);
        runtime.tokio_handle().spawn(async move {
            let _in_flight = in_flight;
            let outcome = reply.await.map_err(|e| send_error_text(&e));
            turn.come().await;
            let sent_ids = match &outcome {
                Ok(outcome) => sent_ids(outcome, &local_ids),
                Err(_) => vec![None; local_ids.len()],
            };
            if let Ok(outcome) = &outcome {
                // A reply without `updateMessageID` still carries the new message: the local
                // copy goes, as `Data::Session::processMessagesIds` never merges it.
                let mut s = session.write().await;
                for (i, (&local, sent)) in local_ids.iter().zip(&sent_ids).enumerate() {
                    let resolved = outcome.messages.iter().any(|p| {
                        p.local_id.msg == local
                            && matches!(p.state, PendingMessageState::Sent { .. })
                    });
                    if !resolved && sent.is_some() {
                        if let Some(&random_id) = random_ids.get(i) {
                            s.unregister_random_id(random_id);
                        }
                        s.delete_messages(peer, &[local]);
                    }
                }
            }
            if outcome.is_err() {
                // The runtime marks the chunks it tried; one that never reached the lane (closed
                // runtime, unknown peer) would otherwise keep its clock forever.
                let mut s = session.write().await;
                for (&local, &random_id) in local_ids.iter().zip(&random_ids) {
                    s.unregister_random_id(random_id);
                    if let Some(msg) = s.message_mut(DataFullMsgId::new(peer, local))
                        && msg.flags.contains(MessageFlags::BEING_SENT)
                    {
                        msg.flags.remove(MessageFlags::BEING_SENT);
                        msg.flags.insert(MessageFlags::SENDING_FAILED);
                    }
                }
            }
            if let Ok(mut r) = resolved.lock() {
                r.push(SendResolution {
                    peer,
                    local_ids,
                    outcome,
                    sent_ids,
                    effect_id,
                    fallback: Vec::new(),
                    cancelled: false,
                    article,
                    reported: false,
                });
            }
            drop(turn);
            bridge.mark_views_changed();
            bridge.notify_ui();
        });
    }
}

impl crate::LiveSession {
    /// Makes the text the server refused the draft of its chat again, unless there is a newer one
    /// (`ApiWrap::sendMessage`, `fail`). The open chat does that itself: only the field knows
    /// whether something new is typed in it.
    pub(crate) fn give_back_refused(&mut self, resolution: &SendResolution) {
        let thread = ThreadKey::Main(from_data_peer(resolution.peer));
        if resolution.outcome.is_ok()
            || resolution.cancelled
            || resolution.article
            || resolution.reported
            || self.load_rich_draft_live(thread).is_some()
        {
            return;
        }
        let sends = self.sends.clone();
        let draft = self.write_session(|s| {
            let mut draft = RichThreadDraft::default();
            let mut taken = Vec::new();
            for &local in &resolution.local_ids {
                let id = DataFullMsgId::new(resolution.peer, local);
                let Some(message) = s.message(id) else {
                    continue;
                };
                if !message.flags.contains(MessageFlags::SENDING_FAILED) || sends.is_local_media(id)
                {
                    continue;
                }
                let Some(part) = draft_of(s, message) else {
                    continue;
                };
                draft.text.append(part.text);
                if message.reply_to.is_some() {
                    draft.reply_to = part.reply_to;
                    draft.reply_quote = part.reply_quote;
                }
                taken.push(local);
            }
            if draft.text.text.is_empty() {
                return None;
            }
            s.delete_messages(resolution.peer, &taken);
            Some(draft)
        });
        if draft.is_some() {
            self.save_rich_draft_live(thread, draft);
        }
    }
}

/// One background media send of [`OptimisticSends::begin_media_send`]: dropping it ends the
/// send and lets the next queued one start (also when the send failed or never ran).
pub(crate) struct MediaSendGuard {
    in_flight: Arc<std::sync::atomic::AtomicUsize>,
    previous: Option<oneshot::Receiver<()>>,
    /// Never sent: dropping it wakes the next send.
    _done: oneshot::Sender<()>,
}

impl MediaSendGuard {
    /// Resolves when the media send queued before this one has finished.
    pub(crate) fn previous(&mut self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let previous = self.previous.take();
        async move {
            if let Some(previous) = previous {
                // The sender is dropped, never sent: either way the previous send is over.
                let _ = previous.await;
            }
        }
    }
}

impl Drop for MediaSendGuard {
    fn drop(&mut self) {
        self.in_flight
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// Server id of each chunk: the id `updateMessageID` resolved, else the new message in that
/// chunk's own reply.
pub(crate) fn sent_ids(
    outcome: &SendMessageOutcome,
    local_ids: &[DataMsgId],
) -> Vec<Option<DataMsgId>> {
    local_ids
        .iter()
        .enumerate()
        .map(|(i, &local)| {
            outcome
                .messages
                .iter()
                .find(|p| p.local_id.msg == local)
                .and_then(|p| match p.state {
                    PendingMessageState::Sent { server_id } => Some(server_id),
                    _ => None,
                })
                .or_else(|| {
                    outcome
                        .updates
                        .get(i)
                        .and_then(|u| crate::session::extract_message_ids_from_updates(u).pop())
                })
        })
        .collect()
}

/// What a local message of the chat `peer` answers, as the message of the server will say it.
pub(crate) fn local_reply(
    session: &Session,
    peer: DataPeerId,
    answered: Option<DataMsgId>,
    quote: Option<&ReplyQuote>,
) -> Option<ReplyInfo> {
    let (other, id) = crate::old_part::reply_target(session, peer, answered?);
    Some(ReplyInfo {
        reply_to_msg_id: Some(id),
        reply_to_peer_id: other,
        quote: quote.is_some(),
        quote_text: quote.map(|quote| {
            crate::convert::ui_text_to_data_text(&tg_text::TextWithEntities {
                text: quote.text.clone(),
                entities: quote.entities.clone(),
            })
        }),
        quote_offset: quote.map(|quote| quote.offset_utf16),
        ..ReplyInfo::default()
    })
}

/// The local message of `chunk` while it is being sent.
pub(crate) fn local_message(
    session: &Session,
    peer: DataPeerId,
    chunk: &PreparedTextChunk,
    options: &SendOptions,
    extras: &QueuedSendExtras,
) -> Message {
    let mut local = Message::new_text(
        peer,
        chunk.local_id.msg,
        Some(extras.send_as.unwrap_or_else(|| session.self_peer_id())),
        now_unix_i32(),
        tg_data::TextWithEntities::new(
            chunk.text.clone(),
            entities_from_tl_for_text(&chunk.text, &chunk.entities, session.self_user_id()),
        ),
    );
    local
        .flags
        .insert(MessageFlags::OUTGOING | MessageFlags::BEING_SENT);
    local.flags.set(MessageFlags::SILENT, options.silent);
    local
        .flags
        .set(MessageFlags::NO_FORWARDS, options.noforwards);
    local
        .flags
        .set(MessageFlags::INVERT_MEDIA, options.invert_media);
    local.preview_removed = options.no_webpage;
    local.effect_id = extras.effect_id.map(EffectId);
    local.reply_to = local_reply(
        session,
        peer,
        extras.reply_to_msg_id,
        extras.reply_quote.as_ref(),
    );
    local
}

/// Stores the local message of each chunk and registers its random id (`ApiWrap::sendMessage`
/// creates the local item before `messages.sendMessage`), then returns the first chunk as the
/// view shows it.
pub(crate) fn store_local_messages(
    session: &mut Session,
    peer: DataPeerId,
    chunks: &[PreparedTextChunk],
    options: &SendOptions,
    extras: &QueuedSendExtras,
) -> Option<HistoryMessage> {
    for chunk in chunks {
        let local = local_message(session, peer, chunk, options, extras);
        session.register_random_id(chunk.random_id, chunk.local_id);
        session.insert_message(local);
    }
    let first = chunks.first()?;
    session
        .message(first.local_id)
        .map(|m| message_to_history_message(session, m))
}

/// Local messages (being sent or failed) of `peer`, oldest first: tdesktop keeps them at the
/// bottom of the history. They are not part of the loaded ranges, so slices add them here.
pub(crate) fn local_messages(session: &Session, peer: DataPeerId) -> Vec<HistoryMessage> {
    session
        .stored_message_ids(peer)
        .take_while(|id| id.is_client())
        .filter_map(|id| session.message(DataFullMsgId::new(peer, id)))
        .filter(|m| {
            m.is_outgoing()
                && m.flags
                    .intersects(MessageFlags::BEING_SENT | MessageFlags::SENDING_FAILED)
        })
        .map(|m| message_to_history_message(session, m))
        .collect()
}

/// History updates for the resolutions of `peer`, built from the session as it is now.
pub(crate) fn resolution_updates(
    session: &Session,
    peer: DataPeerId,
    resolution: &SendResolution,
) -> Vec<HistoryLiveUpdate> {
    if resolution.peer != peer {
        return Vec::new();
    }
    let mut out = Vec::new();
    match &resolution.outcome {
        Ok(_) => {
            for (i, &local) in resolution.local_ids.iter().enumerate() {
                let Some(server_id) = resolution.sent_ids.get(i).copied().flatten() else {
                    continue;
                };
                let Some(mut message) = session
                    .message(DataFullMsgId::new(peer, server_id))
                    .map(|m| message_to_history_message(session, m))
                    .or_else(|| resolution.fallback.get(i).cloned().flatten())
                else {
                    continue;
                };
                if i + 1 == resolution.local_ids.len()
                    && message.extra.effect_id.is_none()
                    && let Some(effect) = resolution.effect_id
                {
                    message.extra.effect_id = Some(effect);
                }
                out.push(HistoryLiveUpdate::LocalMessageSent {
                    local_id: from_data_msg(local),
                    message: Box::new(message),
                });
            }
        }
        Err(_) if resolution.cancelled => {
            out.push(HistoryLiveUpdate::MessagesDeleted(
                resolution
                    .local_ids
                    .iter()
                    .map(|&local| from_data_msg(local))
                    .collect(),
            ));
        }
        Err(error) => {
            let mut error = (!resolution.article && !resolution.reported).then(|| error.clone());
            let mut gone = Vec::new();
            for &local in &resolution.local_ids {
                let failed = session
                    .message(DataFullMsgId::new(peer, local))
                    .is_some_and(|m| m.flags.contains(MessageFlags::SENDING_FAILED));
                if failed && resolution.reported {
                    out.push(HistoryLiveUpdate::LocalMessageNotSent(from_data_msg(local)));
                } else if failed {
                    out.push(HistoryLiveUpdate::LocalMessageFailed {
                        local_id: from_data_msg(local),
                        error: error.take(),
                    });
                } else {
                    // `MESSAGE_EMPTY` destroys the local message (`apiwrap.cpp:4988-4991`).
                    gone.push(from_data_msg(local));
                }
            }
            if !gone.is_empty() {
                out.push(HistoryLiveUpdate::MessagesDeleted(gone));
            }
            if let Some(error) = error {
                // Nothing of the send is left to carry the error: show it on its own.
                out.push(HistoryLiveUpdate::LocalMessageFailed {
                    local_id: from_data_msg(resolution.local_ids.first().copied().unwrap_or(
                        DataMsgId::client_by_index(UI_FIRST_LOCAL_INDEX).unwrap_or(DataMsgId(0)),
                    )),
                    error: Some(error),
                });
            }
        }
    }
    out
}
