//! Forwards, polls, checklists, places, contacts, stickers and GIFs: like [`crate::optimistic_send`]
//! they show at once and go out in the background.
//!
//! The request enters the runtime's send / edit / delete lane before the call returns, so it keeps
//! its place among the texts of the chat; a retry inside the lane repeats the same request with the
//! same random id. In the chat itself the pending message is a local message of the session, in a
//! topic, a thread or the scheduled messages it waits in [`crate::section_sends`].
//!
//! A refused message stays in its list as not sent (`ApiWrap::sendMessageFail`,
//! `HistoryItem::sendFailed`), and [`FinishedSubmit`] tells the view why, whichever chat is open.

use std::collections::HashMap;
use std::sync::Arc;

use tg_api::messaging::PreparedTextChunk;
use tg_api::{SendMessageOutcome, SendOptions};
use tg_data::{
    ForwardInfo, FullMsgId as DataFullMsgId, Message, MessageContent, MessageFlags, MessageMedia,
    MsgId as DataMsgId, Session,
};
use tg_session::LaneRequest;
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};

use tg_app_core::core_types::dto::monoforum::SuggestOptions;
use tg_app_core::history::backend::{HistoryMedia, HistoryMessage};
use tg_app_core::history::pending_sends::{
    FinishedSubmit, ForwardDraft, SendAction, SendPlace, SubmitKind,
};
use tg_app_core::history::sections_model::{ForwardOptions, ThreadKey};
use tg_app_core::stand_in::types::{MsgId, PeerId};

use crate::answer_order::Turn;
use crate::convert::{
    from_data_msg, message_to_history_message, to_data_msg, to_data_peer, ui_text_to_tl_entities,
};
use crate::history_sections::LiveForwardOptions;
use crate::kept_sends::ChatForward;
use crate::media::block_on_runtime;
use crate::optimistic_send::{
    QueuedSendExtras, SendResolution, local_message, send_error_text, store_local_messages,
};
use crate::session::LiveSession;
use crate::upload::SendMediaOptions;

/// Makes the media of a message that needs an upload first. Runs on a blocking thread.
pub(crate) type MediaUpload =
    Box<dyn FnOnce(&LiveSession) -> Result<tl_enums::InputMedia, String> + Send>;

/// What the server said to a request of the lane, with the turn of the answer.
pub(crate) type LaneAnswer = (Turn, Result<tl_enums::Updates, String>);

/// What `messages.sendMedia` sends.
pub(crate) enum MediaSource {
    /// The server has everything.
    Ready(Box<tl_enums::InputMedia>),
    /// Files go up first, in line with the other files being sent.
    Upload(MediaUpload),
}

/// A message for [`LiveSession::queue_media`].
pub(crate) struct MediaSend {
    pub kind: SubmitKind,
    pub target: PeerId,
    /// List that shows it; `None` for the chat itself.
    pub place: Option<SendPlace>,
    /// `reply_to` of the request.
    pub reply: Option<tl_enums::InputReplyTo>,
    pub media: MediaSource,
    /// What the pending message shows.
    pub shown: HistoryMedia,
    pub options: SendMediaOptions,
    pub update_stickersets_order: bool,
}

/// Messages for [`LiveSession::queue_section_request`].
pub(crate) struct SectionRequest {
    pub kind: SubmitKind,
    /// List that shows them.
    pub place: SendPlace,
    /// Chat they go to.
    pub target: PeerId,
    /// The pending messages, with their local ids.
    pub messages: Vec<HistoryMessage>,
    /// Random id of each message.
    pub random_ids: Vec<i64>,
    pub schedule_date: Option<i32>,
    /// Offer of a suggested post.
    pub suggest: Option<SuggestOptions>,
}

/// The place forwards go to, when it is not named by a topic alone.
#[derive(Clone)]
pub(crate) struct ForwardInto {
    pub place: SendPlace,
    /// The person, in the direct messages of a channel.
    pub person: Option<tl_enums::InputReplyTo>,
}

/// The list outside the chat itself that shows a message sent with these options.
pub(crate) fn section_place(
    peer_id: PeerId,
    thread: Option<ThreadKey>,
    schedule_date: Option<i32>,
) -> Option<SendPlace> {
    let thread = thread.unwrap_or(ThreadKey::Main(peer_id));
    let scheduled = schedule_date.is_some();
    (scheduled || !matches!(thread, ThreadKey::Main(_))).then_some(SendPlace { thread, scheduled })
}

/// [`section_place`] of what goes out as `action` says.
pub(crate) fn action_place(action: &SendAction) -> Option<SendPlace> {
    section_place(action.peer_id(), action.thread_key(), action.schedule_date)
}

/// A message on its way into the chat itself.
struct ChatSend {
    kind: SubmitKind,
    peer_id: PeerId,
    /// Local and random id of each message.
    ids: Vec<(DataMsgId, i64)>,
    /// The messages as they were shown while they were sent.
    shown: HashMap<DataMsgId, HistoryMessage>,
    effect_id: Option<u64>,
}

impl LiveSession {
    /// Shows a message with media and sends it in the background; returns the pending message.
    pub(crate) fn queue_media(&self, send: MediaSend) -> Result<HistoryMessage, String> {
        let MediaSend {
            kind,
            target,
            place,
            reply,
            media,
            shown,
            options,
            update_stickersets_order,
        } = send;
        let Some(peer) = self.input_peer(target) else {
            return Err("Peer not found in session.".to_owned());
        };
        let data_peer = to_data_peer(target);
        let send_as = options.send_as.and_then(|p| self.input_peer(p));
        let entities = self.read_session(|s| ui_text_to_tl_entities(&options.caption, s));
        let mut chunk = self.sends.prepare_textless(data_peer);
        chunk.text.clone_from(&options.caption.text);
        chunk.entities.clone_from(&entities);
        let random_id = chunk.random_id;
        let suggested_post = options
            .suggest
            .as_ref()
            .map(crate::layer233_extras::suggest_options_to_tl);
        let request = move |media| {
            LaneRequest::Media(Box::new(tl_fns::messages::SendMedia {
                silent: options.silent,
                background: false,
                clear_draft: options.clear_draft,
                noforwards: false,
                update_stickersets_order,
                invert_media: options.invert_media,
                allow_paid_floodskip: false,
                peer,
                reply_to: reply,
                media,
                message: options.caption.text,
                random_id,
                reply_markup: None,
                entities: (!entities.is_empty()).then_some(entities),
                schedule_date: options.schedule_date,
                schedule_repeat_period: None,
                send_as,
                quick_reply_shortcut: None,
                effect: options.effect_id.map(|id| id as i64),
                allow_paid_stars: None,
                suggested_post,
            }))
        };
        let send_options = SendOptions {
            silent: options.silent,
            invert_media: options.invert_media,
            ..SendOptions::default()
        };
        let extras = QueuedSendExtras {
            reply_to_msg_id: options.reply_to.map(to_data_msg),
            reply_quote: options.reply_quote,
            effect_id: options.effect_id,
            send_as: options.send_as.map(to_data_peer),
            ..QueuedSendExtras::default()
        };
        let pending = if place.is_some() {
            Some(self.read_session(|s| {
                let message = local_message(s, data_peer, &chunk, &send_options, &extras);
                message_to_history_message(s, &message)
            }))
        } else {
            self.sends.set_local_media(chunk.local_id, shown.clone());
            self.write_session(|s| {
                let chunks = std::slice::from_ref(&chunk);
                store_local_messages(s, data_peer, chunks, &send_options, &extras)
            })
        };
        let Some(mut pending) = pending else {
            self.sends.take_local_media(chunk.local_id);
            return Err("sent message was not stored in session".to_owned());
        };
        pending.media = Some(shown);

        let answer = self.media_answer(media, request);
        let Some(place) = place else {
            self.track_chat_send(
                ChatSend {
                    kind,
                    peer_id: target,
                    ids: vec![(chunk.local_id.msg, random_id)],
                    shown: HashMap::from([(chunk.local_id.msg, pending.clone())]),
                    effect_id: options.effect_id,
                },
                answer,
            );
            return Ok(pending);
        };
        let mut shown = self.queue_section_request(
            SectionRequest {
                kind,
                place,
                target,
                messages: vec![pending],
                random_ids: vec![random_id],
                schedule_date: options.schedule_date,
                suggest: options.suggest,
            },
            answer,
        );
        shown
            .pop()
            .ok_or_else(|| "Cannot send an empty message.".to_owned())
    }

    /// Shows an album of files the server has and sends it in the background; returns the pending
    /// messages.
    pub(crate) fn queue_ready_album(
        &self,
        (target, reply): (PeerId, Option<tl_enums::InputReplyTo>),
        place: Option<SendPlace>,
        files: Vec<(tl_enums::InputMedia, HistoryMedia)>,
        options: &SendMediaOptions,
    ) -> Result<Vec<HistoryMessage>, String> {
        let Some(peer) = self.input_peer(target) else {
            return Err("Peer not found in session.".to_owned());
        };
        let data_peer = to_data_peer(target);
        let send_options = SendOptions {
            silent: options.silent,
            ..SendOptions::default()
        };
        let extras = QueuedSendExtras {
            reply_to_msg_id: options.reply_to.map(to_data_msg),
            reply_quote: options.reply_quote.clone(),
            send_as: options.send_as.map(to_data_peer),
            ..QueuedSendExtras::default()
        };
        let mut multi_media = Vec::with_capacity(files.len());
        let mut pending = Vec::with_capacity(files.len());
        let mut ids = Vec::with_capacity(files.len());
        for (media, shown) in files {
            let chunk = self.sends.prepare_textless(data_peer);
            let single = tl_types::InputSingleMedia {
                media,
                random_id: chunk.random_id,
                message: String::new(),
                entities: None,
            };
            multi_media.push(tl_enums::InputSingleMedia::InputSingleMedia(single));
            let message = if place.is_some() {
                Some(self.read_session(|s| {
                    let message = local_message(s, data_peer, &chunk, &send_options, &extras);
                    message_to_history_message(s, &message)
                }))
            } else {
                self.sends.set_local_media(chunk.local_id, shown.clone());
                self.write_session(|s| {
                    let chunks = std::slice::from_ref(&chunk);
                    store_local_messages(s, data_peer, chunks, &send_options, &extras)
                })
            };
            if let Some(mut message) = message {
                message.media = Some(shown);
                pending.push(message);
            }
            ids.push((chunk.local_id.msg, chunk.random_id));
        }
        let request = tl_fns::messages::SendMultiMedia {
            silent: options.silent,
            background: false,
            clear_draft: false,
            noforwards: false,
            update_stickersets_order: false,
            invert_media: false,
            allow_paid_floodskip: false,
            peer,
            reply_to: reply,
            multi_media,
            schedule_date: options.schedule_date,
            send_as: options.send_as.and_then(|peer| self.input_peer(peer)),
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
        };
        let request = LaneRequest::MultiMedia(Box::new(request));
        let turns = &self.submits.turns;
        let (turn, answer) = turns.enter(|| self.runtime().queue_request(request));
        let answer = async move { (turn, answer.await.map_err(|e| send_error_text(&e))) };
        let kind = SubmitKind::Media;
        let Some(place) = place else {
            let shown = pending.iter().map(|m| (to_data_msg(m.id), m.clone()));
            self.track_chat_send(
                ChatSend {
                    kind,
                    peer_id: target,
                    ids,
                    shown: shown.collect(),
                    effect_id: None,
                },
                answer,
            );
            return Ok(pending);
        };
        Ok(self.queue_section_request(
            SectionRequest {
                kind,
                place,
                target,
                messages: pending,
                random_ids: ids.iter().map(|(_, random_id)| *random_id).collect(),
                schedule_date: options.schedule_date,
                suggest: None,
            },
            answer,
        ))
    }

    /// Puts the request into the lane: now, or once its files are uploaded.
    fn media_answer(
        &self,
        media: MediaSource,
        request: impl FnOnce(tl_enums::InputMedia) -> LaneRequest + Send + 'static,
    ) -> impl Future<Output = LaneAnswer> + Send + 'static {
        let turns = self.submits.turns.clone();
        let (ready, upload) = match media {
            MediaSource::Ready(media) => {
                let request = request(*media);
                let ready = turns.enter(|| self.runtime().queue_request(request));
                (Some(ready), None)
            }
            MediaSource::Upload(upload) => {
                let live = self.clone();
                let handle = self.runtime().tokio_handle().clone();
                // Taken here, on the caller's thread, so the files go up in the order of the sends.
                let mut in_flight = self.sends.begin_media_send();
                let task = self.runtime().tokio_handle().spawn_blocking(move || {
                    block_on_runtime(&handle, in_flight.previous());
                    let turns = &live.submits.turns;
                    let request = match upload(&live) {
                        Ok(media) => request(media),
                        Err(error) => return (turns.outside(), Err(error)),
                    };
                    let (turn, sent) = turns.enter(|| live.runtime().queue_request(request));
                    let answer = block_on_runtime(&handle, sent);
                    (turn, answer.map_err(|e| send_error_text(&e)))
                });
                (None, Some(task))
            }
        };
        async move {
            if let Some((turn, ready)) = ready {
                return (turn, ready.await.map_err(|e| send_error_text(&e)));
            }
            let error = match upload {
                Some(task) => match task.await {
                    Ok(answer) => return answer,
                    Err(error) => error.to_string(),
                },
                None => "nothing to send".to_owned(),
            };
            (turns.outside(), Err(error))
        }
    }

    /// Forwards `msg_ids` in the background and returns the pending copies
    /// (`ApiWrap::forwardMessages`, `apiwrap.cpp`: `addNewLocalMessage` for each message, then one
    /// request with their random ids). A message that is not loaded has no pending copy.
    pub(crate) fn queue_forwards(
        &self,
        from_peer: PeerId,
        msg_ids: &[MsgId],
        to_peer: PeerId,
        options: LiveForwardOptions,
        into: Option<ForwardInto>,
    ) -> Result<Vec<HistoryMessage>, String> {
        if msg_ids.is_empty() {
            return Ok(Vec::new());
        }
        if msg_ids.iter().any(|id| id.is_local()) {
            return Err("A message that is still being sent cannot be forwarded.".to_owned());
        }
        if msg_ids.iter().any(|id| id.is_old_part()) {
            if self.old_group(from_peer).is_none() {
                return Err("It is not known yet where the older messages are.".to_owned());
            }
            // One request per group the messages are in (`ApiWrap::forwardMessages`).
            let mut pending = Vec::with_capacity(msg_ids.len());
            for (home, ids) in self.homes(from_peer, msg_ids) {
                pending.extend(self.queue_forwards(home, &ids, to_peer, options, into.clone())?);
            }
            return Ok(pending);
        }
        if self.has_timed_media(from_peer, msg_ids) {
            return Err("Media with a self-destruct timer can't be forwarded.".to_owned());
        }
        let Some(from_input) = self.input_peer(from_peer) else {
            return Err("Source peer not found.".to_owned());
        };
        let Some(to_input) = self.input_peer(to_peer) else {
            return Err("Destination peer not found.".to_owned());
        };
        let from_data = to_data_peer(from_peer);
        let to_data = to_data_peer(to_peer);
        let chunks: Vec<PreparedTextChunk> = msg_ids
            .iter()
            .map(|_| self.sends.prepare_textless(to_data))
            .collect();
        let random_ids: Vec<i64> = chunks.iter().map(|c| c.random_id).collect();
        let request = LaneRequest::Forward(Box::new(tl_fns::messages::ForwardMessages {
            silent: options.silent,
            background: false,
            with_my_score: false,
            drop_author: options.drop_author,
            drop_media_captions: options.drop_media_captions,
            noforwards: false,
            allow_paid_floodskip: false,
            from_ephemeral: false,
            from_peer: from_input,
            id: msg_ids.iter().map(|m| m.0).collect(),
            random_id: random_ids.clone(),
            to_peer: to_input,
            top_msg_id: options.top_msg_id.map(|m| m.0),
            reply_to: into.as_ref().and_then(|into| into.person.clone()),
            schedule_date: options.schedule_date,
            schedule_repeat_period: None,
            send_as: options.send_as.and_then(|p| self.input_peer(p)),
            quick_reply_shortcut: None,
            effect: None,
            video_timestamp: None,
            allow_paid_stars: None,
            suggested_post: None,
        }));
        let copies = |s: &Session| -> Vec<Message> {
            // An album stays one album, apart from the one it is a copy of.
            let mut albums = HashMap::new();
            msg_ids
                .iter()
                .zip(&chunks)
                .filter_map(|(&id, chunk)| {
                    let source = s.message(DataFullMsgId::new(from_data, to_data_msg(id)))?;
                    let mut copy = forwarded_copy(s, source, chunk, &options)?;
                    copy.grouped_id = source
                        .grouped_id
                        .map(|id| *albums.entry(id).or_insert(chunk.random_id as u64));
                    Some(copy)
                })
                .collect()
        };
        let thread = options.top_msg_id.map(|topic_root_id| ThreadKey::Topic {
            peer_id: to_peer,
            topic_root_id,
        });
        let kind = SubmitKind::Forward;
        let place = match into {
            Some(into) => Some(into.place).filter(|place| !place.is_chat()),
            None => section_place(to_peer, thread, options.schedule_date),
        };
        if let Some(place) = place {
            let (random_ids, messages): (Vec<i64>, Vec<HistoryMessage>) = self.read_session(|s| {
                copies(s)
                    .iter()
                    .filter_map(|copy| {
                        let chunk = chunks.iter().find(|c| c.local_id.msg == copy.id)?;
                        Some((chunk.random_id, message_to_history_message(s, copy)))
                    })
                    .unzip()
            });
            if !messages.is_empty() {
                let turns = &self.submits.turns;
                let (turn, answer) = turns.enter(|| self.runtime().queue_request(request));
                return Ok(self.queue_section_request(
                    SectionRequest {
                        kind,
                        place,
                        target: to_peer,
                        messages,
                        random_ids,
                        schedule_date: options.schedule_date,
                        suggest: None,
                    },
                    async move { (turn, answer.await.map_err(|e| send_error_text(&e))) },
                ));
            }
        }
        // Without a pending copy in a section the answer is applied the way the chat does it.
        let pending: Vec<HistoryMessage> = self.write_session(|s| {
            let copies = if place.is_none() {
                copies(s)
            } else {
                Vec::new()
            };
            copies
                .into_iter()
                .filter_map(|copy| {
                    let id = DataFullMsgId::new(to_data, copy.id);
                    let chunk = chunks.iter().find(|c| c.local_id == id)?;
                    s.register_random_id(chunk.random_id, id);
                    s.insert_message(copy);
                    s.message(id).map(|m| message_to_history_message(s, m))
                })
                .collect()
        });
        self.kept_sends.begin_forward(ChatForward {
            to: to_peer,
            draft: ForwardDraft {
                from_peer,
                msg_ids: msg_ids.to_vec(),
                options: ForwardOptions {
                    drop_author: options.drop_author,
                    drop_media_captions: options.drop_media_captions,
                },
            },
            copies: chunks
                .iter()
                .map(|c| {
                    let shown = pending.iter().any(|m| to_data_msg(m.id) == c.local_id.msg);
                    shown.then_some(c.local_id.msg)
                })
                .collect(),
            first: chunks[0].local_id.msg,
            plain: place.is_none(),
            refused: false,
        });
        let turns = &self.submits.turns;
        let (turn, answer) = turns.enter(|| self.runtime().queue_request(request));
        self.track_chat_send(
            ChatSend {
                kind,
                peer_id: to_peer,
                ids: chunks
                    .iter()
                    .map(|c| (c.local_id.msg, c.random_id))
                    .collect(),
                shown: pending
                    .iter()
                    .map(|m| (to_data_msg(m.id), m.clone()))
                    .collect(),
                effect_id: None,
            },
            async move { (turn, answer.await.map_err(|e| send_error_text(&e))) },
        );
        Ok(pending)
    }

    /// Waits for the answer to a message of the chat itself, then puts the sent message in the
    /// place of the pending one or marks that one as not sent.
    fn track_chat_send(
        &self,
        send: ChatSend,
        answer: impl Future<Output = LaneAnswer> + Send + 'static,
    ) {
        let ChatSend {
            kind,
            peer_id,
            ids,
            mut shown,
            effect_id,
        } = send;
        let peer = to_data_peer(peer_id);
        let session = Arc::clone(self.runtime().session());
        let live = self.clone();
        let sends = self.sends.clone();
        let submits = self.submits.clone();
        let bridge = Arc::clone(self.bridge_state());
        let in_flight = sends.begin_text_send();
        bridge.notify_ui();
        self.runtime().tokio_handle().spawn(async move {
            let _in_flight = in_flight;
            let (mut turn, answer) = answer.await;
            turn.come().await;
            {
                let mut s = session.write().await;
                for &(local, random_id) in &ids {
                    s.unregister_random_id(random_id);
                    let id = DataFullMsgId::new(peer, local);
                    if answer.is_ok() {
                        // The sent message replaced it, or comes on its own: without
                        // `updateMessageID` the two are not merged.
                        if s.message(id).is_some() {
                            s.delete_messages(peer, &[local]);
                        }
                        sends.take_local_media(id);
                    } else if let Some(message) = s.message_mut(id) {
                        message.flags.remove(MessageFlags::BEING_SENT);
                        message.flags.insert(MessageFlags::SENDING_FAILED);
                    }
                }
            }
            let local_ids: Vec<DataMsgId> = ids.iter().map(|&(local, _)| local).collect();
            if kind == SubmitKind::Forward
                && let Some(&first) = local_ids.first()
            {
                live.kept_sends.forward_answered(first, answer.is_ok());
            }
            let sent_ids = match &answer {
                Ok(updates) => {
                    let random_ids: Vec<i64> = ids.iter().map(|&(_, random)| random).collect();
                    sent_message_ids(updates, &random_ids)
                }
                Err(_) => vec![None; ids.len()],
            };
            if kind == SubmitKind::Poll {
                note_sent_polls(&live, peer_id, local_ids.iter().copied(), &sent_ids);
            }
            // The session may not hold the sent message: then the pending one stays, as sent.
            let fallback = local_ids
                .iter()
                .zip(&sent_ids)
                .map(|(local, sent)| {
                    let mut message = shown.remove(local)?;
                    message.id = from_data_msg((*sent)?);
                    message.is_sending = false;
                    Some(message)
                })
                .collect();
            submits.finished(
                turn.number(),
                FinishedSubmit {
                    peer_id,
                    msg_id: local_ids.first().copied().map_or(MsgId(0), from_data_msg),
                    kind,
                    message: None,
                    sent: sent_ids
                        .iter()
                        .flatten()
                        .copied()
                        .map(from_data_msg)
                        .collect(),
                    error: answer.as_ref().err().cloned(),
                },
            );
            sends.push_resolution(SendResolution {
                peer,
                local_ids,
                outcome: answer.map(|updates| SendMessageOutcome {
                    messages: Vec::new(),
                    updates: vec![updates],
                }),
                sent_ids,
                effect_id,
                fallback,
                cancelled: false,
                article: false,
                reported: true,
            });
            drop(turn);
            bridge.mark_views_changed();
            bridge.notify_ui();
        });
    }
}

/// The pending copy of `source` while it is being forwarded.
fn forwarded_copy(
    session: &Session,
    source: &Message,
    chunk: &PreparedTextChunk,
    options: &LiveForwardOptions,
) -> Option<Message> {
    let mut content = source.content.clone();
    let MessageContent::Regular { text, media } = &mut content else {
        return None;
    };
    if options.drop_media_captions && !matches!(media, MessageMedia::Empty) {
        *text = tg_data::TextWithEntities::default();
    }
    let send_options = SendOptions {
        silent: options.silent,
        ..SendOptions::default()
    };
    let extras = QueuedSendExtras {
        send_as: options.send_as.map(to_data_peer),
        ..QueuedSendExtras::default()
    };
    let mut copy = local_message(session, chunk.local_id.peer, chunk, &send_options, &extras);
    copy.content = content;
    copy.via_bot_id = source.via_bot_id;
    if !options.drop_author {
        copy.forward_from = source
            .forward_from
            .clone()
            .or_else(|| Some(original_of(source)));
    }
    Some(copy)
}

/// The forward header of a copy of `source`, which is no forward itself.
fn original_of(source: &Message) -> ForwardInfo {
    let is_post = source.from_id.is_none() || source.from_id == Some(source.peer_id);
    let channel_post = is_post && source.peer_id.to_channel().is_some();
    ForwardInfo {
        from_id: Some(source.from_id.unwrap_or(source.peer_id)),
        date: source.date,
        channel_post: channel_post.then_some(source.id),
        post_author: source.post_author.clone(),
        ..ForwardInfo::default()
    }
}

/// Tells the polls their server ids.
pub(crate) fn note_sent_polls(
    live: &LiveSession,
    peer_id: PeerId,
    local_ids: impl Iterator<Item = DataMsgId>,
    sent_ids: &[Option<DataMsgId>],
) {
    for (local, sent) in local_ids.zip(sent_ids) {
        if let Some(sent) = *sent {
            let (local, sent) = (from_data_msg(local), from_data_msg(sent));
            crate::compose_ai::poll_sent(live, peer_id, local, sent);
        }
    }
}

/// Server id of each message sent with `random_ids`: from `updateMessageID`, else from the new
/// messages in the answer when there is one for each.
pub(crate) fn sent_message_ids(
    updates: &tl_enums::Updates,
    random_ids: &[i64],
) -> Vec<Option<DataMsgId>> {
    let resolved: Vec<Option<DataMsgId>> = random_ids
        .iter()
        .map(|&random_id| resolved_id(updates, random_id))
        .collect();
    if resolved.iter().any(Option::is_some) {
        return resolved;
    }
    let mut new = crate::session::extract_message_ids_from_updates(updates);
    if new.is_empty() {
        new = crate::history_sections::new_scheduled_ids(updates)
            .into_iter()
            .map(to_data_msg)
            .collect();
    }
    match random_ids {
        [_] => vec![new.pop()],
        _ if new.len() == random_ids.len() => new.into_iter().map(Some).collect(),
        _ => resolved,
    }
}

fn resolved_id(updates: &tl_enums::Updates, random_id: i64) -> Option<DataMsgId> {
    let list = match updates {
        tl_enums::Updates::Updates(u) => &u.updates,
        tl_enums::Updates::Combined(c) => &c.updates,
        _ => return None,
    };
    list.iter().find_map(|update| match update {
        tl_enums::Update::MessageID(m) if m.random_id == random_id => {
            Some(DataMsgId(i64::from(m.id)))
        }
        _ => None,
    })
}
