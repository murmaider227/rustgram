//! Live Layer-233 rich message RPCs (`messages.sendMessage` / `messages.editMessage` /
//! `messages.getRichMessage`) and per-session rich-message store for [`LiveSession`].
//!
//! Port origin: `Telegram/SourceFiles/api/api_sending.cpp` (`SendRichMessage`),
//! `Telegram/SourceFiles/api/api_editing.cpp` (`EditRichMessage`), and
//! `Telegram/SourceFiles/iv/iv_rich_page.cpp`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use tg_api::SendOptions;
use tg_api::convert::apply_tl_users_and_chats;
use tg_api::messaging::PreparedTextChunk;
use tg_data::{FullMsgId as DataFullMsgId, MessageContent, Session, TextWithEntities as DataText};
use tg_iv::rich_page::{RichPage, flatten_rich_page_summary};
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};
use tokio::sync::RwLock;

use crate::article_saves::Article;
use crate::background_edits::{ArticleEdit, Edit};
use crate::convert::{
    from_data_msg, from_data_peer, message_to_history_message, now_unix_i32, to_data_msg,
    to_data_peer,
};
use crate::optimistic_send::{QueuedSendExtras, SendResolution, store_local_messages};
use crate::session::LiveSession;
use tg_app_core::core_types::dto::rich_message::{RichMessagePayload, payload_from_tl_enum};
use tg_app_core::history::backend::HistoryMessage;
use tg_app_core::history::pending_sends::{FinishedSubmit, SubmitKind};
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::{MsgId, PeerId};

// ============================================================================
// Per-Session Rich Message Cache (`Weak<RwLock<Session>>` keyed, matching live/webview.rs)
// ============================================================================

#[derive(Default)]
struct RichMessageStore {
    by_msg: HashMap<(PeerId, MsgId), RichMessagePayload>,
}

type StoreRegistry = Mutex<Vec<(Weak<RwLock<Session>>, Arc<Mutex<RichMessageStore>>)>>;

fn store_registry() -> &'static StoreRegistry {
    static REGISTRY: OnceLock<StoreRegistry> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

fn store_for_session(session: &Arc<RwLock<Session>>) -> Arc<Mutex<RichMessageStore>> {
    let key = Arc::downgrade(session);
    let mut guard = store_registry().lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|(weak, _)| weak.strong_count() > 0);
    if let Some((_, store)) = guard.iter().find(|(weak, _)| Weak::ptr_eq(weak, &key)) {
        return Arc::clone(store);
    }
    let store = Arc::new(Mutex::new(RichMessageStore::default()));
    guard.push((key, Arc::clone(&store)));
    store
}

/// Records a [`RichMessagePayload`] for `(peer_id, msg_id)` in `session`'s live cache.
pub fn cache_rich_message(
    session: &Arc<RwLock<Session>>,
    peer_id: PeerId,
    msg_id: MsgId,
    payload: RichMessagePayload,
) {
    let store = store_for_session(session);
    if let Ok(mut guard) = store.lock() {
        guard.by_msg.insert((peer_id, msg_id), payload);
    }
}

/// Looks up a cached [`RichMessagePayload`] for `(peer_id, msg_id)`.
#[must_use]
pub fn get_cached_rich_message(
    session: &Arc<RwLock<Session>>,
    peer_id: PeerId,
    msg_id: MsgId,
) -> Option<RichMessagePayload> {
    let store = store_for_session(session);
    store
        .lock()
        .ok()
        .and_then(|g| g.by_msg.get(&(peer_id, msg_id)).cloned())
}

/// Attaches cached [`RichMessagePayload`]s onto a slice of [`HistoryMessage`]s.
pub fn attach_cached_rich_messages(
    session: &Arc<RwLock<Session>>,
    messages: &mut [HistoryMessage],
) {
    let store = store_for_session(session);
    let Ok(guard) = store.lock() else {
        return;
    };
    if guard.by_msg.is_empty() {
        return;
    }
    for msg in messages {
        // `Element::validateText`: a restricted message shows only the server's reason.
        if msg.extra.rich_message.is_none()
            && !msg.extra.restricted
            && let Some(payload) = guard.by_msg.get(&(msg.peer_id, msg.id))
        {
            msg.extra.rich_message = Some(payload.clone());
        }
    }
}

/// Scans an incoming TL [`tl_enums::Updates`] batch and caches any `Message::rich_message`
/// payloads via [`tg_iv::rich_page::rich_page_from_tl_rich_message`].
pub fn record_rich_messages_from_updates(
    session: &Arc<RwLock<Session>>,
    updates: &tl_enums::Updates,
    self_uid: i64,
) {
    match updates {
        tl_enums::Updates::Updates(u) => {
            for upd in &u.updates {
                record_rich_from_single_update(session, upd, self_uid);
            }
        }
        tl_enums::Updates::Combined(u) => {
            for upd in &u.updates {
                record_rich_from_single_update(session, upd, self_uid);
            }
        }
        _ => {}
    }
}

fn record_rich_from_single_update(
    session: &Arc<RwLock<Session>>,
    upd: &tl_enums::Update,
    self_uid: i64,
) {
    let tl_msg = match upd {
        tl_enums::Update::NewMessage(u) => &u.message,
        tl_enums::Update::NewChannelMessage(u) => &u.message,
        tl_enums::Update::EditMessage(u) => &u.message,
        tl_enums::Update::EditChannelMessage(u) => &u.message,
        _ => return,
    };
    record_rich_from_tl_message(session, tl_msg, self_uid);
}

fn record_rich_from_tl_message(
    session: &Arc<RwLock<Session>>,
    tl_msg: &tl_enums::Message,
    self_uid: i64,
) {
    let tl_enums::Message::Message(m) = tl_msg else {
        return;
    };
    let Some(ref rm) = m.rich_message else {
        return;
    };
    let peer_id = peer_id_from_tl_peer(&m.peer_id, m.out, m.from_id.as_ref(), self_uid);
    let payload = payload_from_tl_enum(rm);
    cache_rich_message(session, peer_id, MsgId(m.id), payload);
}

fn peer_id_from_tl_peer(
    peer: &tl_enums::Peer,
    is_out: bool,
    from_id: Option<&tl_enums::Peer>,
    self_uid: i64,
) -> PeerId {
    match peer {
        tl_enums::Peer::User(u) => {
            if !is_out
                && u.user_id == self_uid
                && let Some(tl_enums::Peer::User(fu)) = from_id
            {
                PeerId::from_user(fu.user_id as u64)
            } else {
                PeerId::from_user(u.user_id as u64)
            }
        }
        tl_enums::Peer::Chat(c) => PeerId::from_chat(c.chat_id as u64),
        tl_enums::Peer::Channel(ch) => PeerId::from_channel(ch.channel_id as u64),
    }
}

fn make_input_reply(reply_to: MsgId) -> tl_enums::InputReplyTo {
    tl_enums::InputReplyTo::Message(tl_types::InputReplyToMessage {
        quote_rich: None,
        reply_to_msg_id: reply_to.0,
        top_msg_id: None,
        reply_to_peer_id: None,
        quote_text: None,
        quote_entities: None,
        quote_offset: None,
        monoforum_peer_id: None,
        todo_item_id: None,
        poll_option: None,
    })
}

/// Sends a Layer-233 rich message via `messages.sendMessage` with `rich_message: Some(...)`.
/// `is_draft`: the draft of the chat, if it is an Article, is this one and goes with it.
pub fn send_rich_message_live(
    live: &mut LiveSession,
    peer_id: PeerId,
    input: tl_types::InputRichMessage,
    page: RichPage,
    reply_to: Option<MsgId>,
    silent: bool,
    is_draft: bool,
) -> Result<HistoryMessage, String> {
    if live.input_peer(peer_id).is_none() {
        return Err("Peer not found in session.".to_owned());
    }
    let data_peer = to_data_peer(peer_id);
    let payload = RichMessagePayload::from_page_and_input(page.clone(), &input);
    let summary = flatten_rich_page_summary(&page, true).text;
    let chunk = live.sends.prepare_textless(data_peer);
    let local_id = from_data_msg(chunk.local_id.msg);
    // The list and the reply headers show the summary; the request carries only the Article.
    let shown = PreparedTextChunk {
        text: summary,
        ..chunk.clone()
    };
    // Who the messages of this chat are sent as; the editor has no choice of its own.
    let send_as = live.default_send_as_peer_live(peer_id);
    let options = SendOptions {
        silent,
        send_as: send_as.and_then(|peer| live.input_peer(peer)),
        // The Article was written in its own window: text in the field stays a draft. Only the
        // draft of the Article itself goes.
        clear_draft: is_draft && live.has_article_draft(ThreadKey::Main(peer_id)),
        rich_message: Some(Box::new(tl_enums::InputRichMessage::InputRichMessage(
            input.clone(),
        ))),
        ..SendOptions::default()
    };
    let extras = QueuedSendExtras {
        reply_to_msg_id: reply_to.map(to_data_msg),
        send_as: send_as.map(to_data_peer),
        article: true,
        ..QueuedSendExtras::default()
    };
    if let Some(message) = payload.tl_rich_message.clone() {
        live.sends
            .set_article(chunk.local_id, Article { message, input });
    }
    cache_rich_message(live.runtime().session(), peer_id, local_id, payload.clone());
    let mut message = live
        .write_session(|s| store_local_messages(s, data_peer, &[shown], &options, &extras))
        .ok_or_else(|| "sent message was not stored in session".to_owned())?;
    message.extra.rich_message = Some(payload);
    live.sends.clone().queue(
        live,
        data_peer,
        vec![chunk],
        reply_to.map(make_input_reply),
        options,
        &extras,
    );
    if is_draft {
        live.drop_article_draft(peer_id);
    }
    Ok(message)
}

/// The server took the Articles of `resolution`: they keep their content under the new id, also
/// when the answer does not repeat it.
pub(crate) fn article_sent(live: &LiveSession, resolution: &SendResolution) {
    if !resolution.article {
        return;
    }
    let peer_id = from_data_peer(resolution.peer);
    let session = Arc::clone(live.runtime().session());
    for (&local, sent) in resolution.local_ids.iter().zip(&resolution.sent_ids) {
        let local_id = from_data_msg(local);
        let _ = live
            .sends
            .take_article(DataFullMsgId::new(resolution.peer, local));
        let payload = store_for_session(&session)
            .lock()
            .ok()
            .and_then(|mut store| store.by_msg.remove(&(peer_id, local_id)));
        if let (Some(payload), Some(sent)) = (payload, sent) {
            let sent_id = from_data_msg(*sent);
            if get_cached_rich_message(&session, peer_id, sent_id).is_none() {
                cache_rich_message(&session, peer_id, sent_id, payload.clone());
            }
            let summary = flatten_rich_page_summary(&payload.page, true).text;
            live.write_session(|s| {
                if let Some(m) = s.message_mut(DataFullMsgId::new(resolution.peer, *sent))
                    && let MessageContent::Regular { text, .. } = &mut m.content
                    && text.text.is_empty()
                {
                    *text = DataText::plain(summary);
                }
            });
        }
        live.submits.finished(
            0,
            FinishedSubmit {
                peer_id,
                msg_id: local_id,
                kind: SubmitKind::Article,
                message: None,
                error: None,
                ..FinishedSubmit::default()
            },
        );
    }
}

/// The server refused the Article of `resolution`: the view gives it back in the editor. Returns
/// `false` when it is no Article.
pub(crate) fn article_refused(
    live: &LiveSession,
    resolution: &SendResolution,
    error: &str,
) -> bool {
    if resolution.article {
        for &local in &resolution.local_ids {
            live.submits.finished(
                0,
                FinishedSubmit {
                    peer_id: from_data_peer(resolution.peer),
                    msg_id: from_data_msg(local),
                    kind: SubmitKind::Article,
                    message: None,
                    error: Some(error.to_owned()),
                    ..FinishedSubmit::default()
                },
            );
        }
    }
    resolution.article
}

/// What a message with an Article shows.
#[derive(Debug, Clone)]
pub(crate) struct ArticleContent {
    payload: Option<RichMessagePayload>,
    text: DataText,
    edit_date: Option<i32>,
}

impl ArticleContent {
    /// The text the chat list shows for it.
    pub(crate) fn summary(&self) -> &str {
        &self.text.text
    }
}

impl LiveSession {
    fn article_content(&self, peer_id: PeerId, msg_id: MsgId) -> Option<ArticleContent> {
        let payload = get_cached_rich_message(self.runtime().session(), peer_id, msg_id);
        self.read_session(|s| {
            let id = DataFullMsgId::new(to_data_peer(peer_id), to_data_msg(msg_id));
            let message = s.message(id)?;
            Some(ArticleContent {
                payload,
                text: message.text().cloned().unwrap_or_default(),
                edit_date: message.edit_date,
            })
        })
    }

    /// Shows `content` in the message `msg_id`.
    pub(crate) fn show_article(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        content: ArticleContent,
    ) -> Option<HistoryMessage> {
        let ArticleContent {
            payload,
            text,
            edit_date,
        } = content;
        if let Ok(mut store) = store_for_session(self.runtime().session()).lock() {
            match payload.clone() {
                Some(payload) => store.by_msg.insert((peer_id, msg_id), payload),
                None => store.by_msg.remove(&(peer_id, msg_id)),
            };
        }
        let mut message = self.write_session(|s| {
            let id = DataFullMsgId::new(to_data_peer(peer_id), to_data_msg(msg_id));
            let message = s.message_mut(id)?;
            if let MessageContent::Regular { text: shown, .. } = &mut message.content {
                *shown = text;
            }
            message.edit_date = edit_date;
            s.message(id).map(|m| message_to_history_message(s, m))
        })?;
        message.extra.rich_message = payload;
        self.bridge_state().notify_ui();
        Some(message)
    }
}

/// Edits an existing Layer-233 rich message via `messages.editMessage` with `rich_message: Some(...)`.
pub fn edit_rich_message_live(
    live: &mut LiveSession,
    peer_id: PeerId,
    msg_id: MsgId,
    input: tl_types::InputRichMessage,
    page: RichPage,
) -> Result<HistoryMessage, String> {
    let Some(input_peer) = live.input_peer(peer_id) else {
        return Err("Peer not found in session.".to_owned());
    };
    // A refused edit goes back to what the server has, not to an edit it did not answer yet.
    let old = live
        .submits
        .confirmed(peer_id, msg_id)
        .unwrap_or_else(|| live.article_content(peer_id, msg_id));
    let new = ArticleContent {
        payload: Some(RichMessagePayload::from_page_and_input(
            page.clone(),
            &input,
        )),
        text: DataText::plain(flatten_rich_page_summary(&page, true).text),
        edit_date: Some(now_unix_i32()),
    };

    let req = tl_fns::messages::EditMessage {
        no_webpage: false,
        invert_media: false,
        peer: input_peer,
        id: msg_id.0,
        message: None,
        media: None,
        reply_markup: None,
        entities: None,
        schedule_date: None,
        schedule_repeat_period: None,
        quick_reply_shortcut_id: None,
        rich_message: Some(tl_enums::InputRichMessage::InputRichMessage(input)),
    };

    let message = live
        .show_article(peer_id, msg_id, new.clone())
        .ok_or_else(|| "Edited rich message not found in session.".to_owned())?;
    live.queue_edit(
        peer_id,
        msg_id,
        req,
        Edit::Article(Box::new(ArticleEdit { new, old })),
    );
    Ok(message)
}

/// Fetches the full Layer-233 `RichMessage` for `(peer_id, msg_id)` via `messages.getRichMessage`
/// and caches its decoded [`RichMessagePayload`].
pub fn fetch_rich_message_live(
    live: &LiveSession,
    peer_id: PeerId,
    msg_id: MsgId,
) -> Result<Option<RichMessagePayload>, String> {
    let Some(input_peer) = live.input_peer(peer_id) else {
        return Err("Peer not found in session.".to_owned());
    };
    let req = tl_fns::messages::GetRichMessage {
        peer: input_peer,
        id: msg_id.0,
    };
    let resp = live.invoke_rpc(req)?;
    // Apply accompanying `users` and `chats` to `Session` so peers referenced inside the hydrated
    // rich message resolve locally (`Telegram/SourceFiles/iv/iv_rich_page.cpp`).
    let (messages, users, chats, channel_pts) = match resp {
        tl_enums::messages::Messages::Messages(m) => (m.messages, m.users, m.chats, None),
        tl_enums::messages::Messages::Slice(m) => (m.messages, m.users, m.chats, None),
        tl_enums::messages::Messages::ChannelMessages(m) => {
            (m.messages, m.users, m.chats, (m.pts > 0).then_some(m.pts))
        }
        tl_enums::messages::Messages::NotModified(_) => (Vec::new(), Vec::new(), Vec::new(), None),
    };
    if let Some(pts) = channel_pts
        && let Some(ch_id) = crate::convert::to_data_peer(peer_id).to_channel()
    {
        let _ = live.apply_channel_pts(ch_id, pts, 0);
    }
    if !users.is_empty() || !chats.is_empty() {
        live.write_session(|s| {
            apply_tl_users_and_chats(s, &users, &chats);
        });
    }
    let session_arc = Arc::clone(live.runtime().session());
    let self_uid = live.read_session(|s| s.self_user_id().0 as i64);
    for msg in &messages {
        record_rich_from_tl_message(&session_arc, msg, self_uid);
    }
    Ok(get_cached_rich_message(&session_arc, peer_id, msg_id))
}
