//! Clicks on hashtags, cashtags, bot commands and name mentions in message text.
//!
//! Port origin: `HashtagClickHandler` / `CashtagClickHandler` (`SearchByHashtag`),
//! `BotCommandClickHandler` and `MentionNameClickHandler` (`core/click_handler_types.cpp`), which
//! reach `HistoryInner::elementSearchInList` / `elementSendBotCommand` and
//! `SessionController::showPeerInfo`, and `Bot::WrapCommandInChat` (`chat_helpers/bot_command.cpp`).
//!
//! The text renderers report these entities as [`EntityLink`] targets; the inner widget turns them
//! into [`InnerEvent::EntityLink`](crate::history::inner::InnerEvent::EntityLink) with the message
//! id, and the history widget handles them here, before the generic link router.

use tg_bots::commands::{BotStatus, wrap_command_in_chat};
use tg_bots::stand_in::PeerKind as BotPeerKind;
use tg_text::TextWithEntities;
use tg_ui::entity_link::EntityLink;

use crate::history::backend::{HistoryBackend, HistoryPeerInfo, SendMessageRequest, to_bot_peer};
use crate::history::{HistoryAction, HistoryWidget};
use tg_app_core::dialogs::backend::SearchPlace;
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::{MsgId, PeerId, PeerKind};

/// `Bot::WrapCommandInChat` for a command clicked in a message: only a group (`isChat` /
/// `isMegagroup`) adds `@bot`, and only for a message from a bot with a username.
pub(crate) fn clicked_command_text(
    chat_kind: PeerKind,
    command: &str,
    sender_bot_username: Option<&str>,
    group_bot_status: BotStatus,
) -> String {
    match (chat_kind, sender_bot_username) {
        (PeerKind::Group, Some(bot)) => wrap_command_in_chat(group_bot_status, command, bot),
        _ => command.to_owned(),
    }
}

/// A search the list of chats does for the chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnSearch {
    /// The chat.
    pub peer_id: PeerId,
    /// The part of it that is open.
    pub place: Option<SearchPlace>,
    /// What is looked for.
    pub query: String,
}

impl HistoryWidget {
    /// Opens the in-chat search with `query` (`HistoryInner::elementSearchInList`).
    pub fn search_in_chat(&mut self, query: &str) {
        self.compose_search.open(query);
        self.search_open = true;
    }

    /// Whether the window has the list of chats beside the chat: the search is there then
    /// (`MainWidget::searchMessages`), and not in this view.
    pub const fn set_searches_in_column(&mut self, in_column: bool) {
        self.searches_in_column = in_column;
    }

    /// A search for the list of chats, asked for since the last call: where and what.
    pub fn take_column_search(&mut self) -> Option<ColumnSearch> {
        self.column_search.take()
    }

    /// The open part of the chat a search can be narrowed to, and its chat.
    #[must_use]
    pub fn search_place(&self) -> Option<(PeerId, SearchPlace)> {
        let open = self.open_place.as_ref().filter(|o| !o.place.scheduled)?;
        match open.place.thread {
            ThreadKey::Topic {
                peer_id,
                topic_root_id,
            } => Some((peer_id, SearchPlace::Thread(topic_root_id))),
            ThreadKey::SavedSublist {
                peer_id,
                sublist_peer_id,
            } => Some((peer_id, SearchPlace::Saved(sublist_peer_id))),
            ThreadKey::Main(_) | ThreadKey::Replies { .. } => None,
        }
    }

    /// Searches `query` where the person is: in the open topic or saved chat, else in the chat
    /// (`SessionNavigation::searchInChat`).
    pub fn start_search(&mut self, query: &str) {
        let place = self.search_place();
        if !self.searches_in_column {
            // The search is a part of the chat.
            self.active_section = None;
            self.monoforum_active = None;
            self.search_in_chat(query);
            return;
        }
        self.close_chat_search();
        self.column_search = Some(ColumnSearch {
            peer_id: place.map_or(self.active_peer, |(peer_id, _)| peer_id),
            place: place.map(|(_, place)| place),
            query: query.to_owned(),
        });
    }

    /// Shows a found message in the open part of the chat.
    pub fn show_found_in_place(
        &mut self,
        msg_id: MsgId,
        backend: &dyn HistoryBackend,
        now_ms: i64,
    ) {
        self.show_message_in_list(msg_id, backend, now_ms);
    }

    /// Searches `query` in `peer_id` once that chat is on the screen.
    pub fn search_on_open(&mut self, peer_id: PeerId, query: String) {
        // The search is a part of the chat: a topic, comments or another place over it closes
        // (`MainWidget::searchMessages`, `closeFirstSection`).
        self.active_section = None;
        self.monoforum_active = None;
        self.search_when_open = Some((peer_id, query));
    }

    /// Opens the search that waited for the chat that is on the screen now.
    pub(super) fn open_waiting_search(&mut self) {
        // Another chat was opened instead: the search is not wanted any more.
        if let Some((peer, query)) = self.search_when_open.take()
            && peer == self.active_peer
        {
            self.start_search(&query);
        }
    }

    /// Handles a click on `link` in the text of message `msg_id`.
    pub(super) fn handle_entity_link(
        &mut self,
        msg_id: MsgId,
        link: EntityLink,
        peer_id: PeerId,
        peer_info: &HistoryPeerInfo,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        match link {
            EntityLink::Hashtag(tag) | EntityLink::Cashtag(tag) => {
                if EntityLink::split_tag(&tag).is_some() {
                    return Some(HistoryAction::SearchTag(tag));
                }
                self.start_search(&tag);
                None
            }
            EntityLink::BotCommand(command) => {
                let text = self.command_in_chat(msg_id, &command, peer_id, peer_info, backend);
                self.send_bot_command_text(text, peer_id, peer_info, backend, now_secs)
            }
            EntityLink::MentionName(user_id) => {
                Some(HistoryAction::OpenPeerProfile(PeerId::from_user(user_id)))
            }
            EntityLink::InlineBot(bot) => {
                // `HistoryWidget::insertBotCommand`, `ChatWidget::listHandleViaClick`
                if peer_info.summary.can_send && self.why_read_only(&*backend).is_none() {
                    let now_ms = (now_secs.max(0.0) * 1000.0) as u64;
                    self.compose.write_inline_bot(&bot, now_ms);
                }
                None
            }
            EntityLink::MediaTimestamp {
                msg_id: media,
                seconds,
            } => {
                let media = MsgId(i32::try_from(media).ok()?);
                self.play_from(peer_id, (msg_id, media), seconds, backend)
            }
        }
    }

    /// Plays the video, song or voice message `msg_id` from `seconds` (`OpenMediaTimestamp`). The
    /// time is in the text of `holder`, which can answer a message that is not loaded.
    fn play_from(
        &mut self,
        peer_id: PeerId,
        (holder, msg_id): (MsgId, MsgId),
        seconds: u32,
        backend: &dyn HistoryBackend,
    ) -> Option<HistoryAction> {
        use crate::history::backend::HistoryMedia;
        let msg = match self.find_loaded_message(msg_id) {
            // A message of another chat can have the number of one here.
            // So can one of the chat and a scheduled one.
            Some(msg)
                if !self.list().is_scheduled()
                    && (holder == msg_id || !self.answers_another_chat(holder, peer_id)) =>
            {
                msg.clone()
            }
            _ => {
                let answered = self.find_loaded_message(holder)?.extra.answered.as_ref()?;
                let msg = (*answered.message).clone();
                if msg.peer_id == peer_id {
                    let list = self.list_mut();
                    list.request_media_descriptor(peer_id, msg_id, backend);
                }
                msg
            }
        };
        let peer_id = msg.peer_id;
        let part_of = |total: u32| Some(f64::from(seconds) / f64::from(total.max(1)));
        match &msg.media {
            Some(HistoryMedia::Voice(voice)) => {
                self.list_mut().media_runtime_mut().toggle_or_seek_voice(
                    peer_id,
                    msg_id,
                    &msg.sender_name,
                    voice.duration_secs,
                    part_of(voice.duration_secs),
                );
                None
            }
            Some(HistoryMedia::Document(song)) => {
                let runtime = self.list_mut().media_runtime_mut();
                let total = runtime.descriptor(msg_id)?.music_duration_secs?;
                runtime.toggle_or_seek_music(peer_id, msg_id, song, part_of(total));
                None
            }
            _ => Some(HistoryAction::OpenVideoAt {
                peer_id,
                msg_id,
                position_ms: i64::from(seconds) * 1000,
            }),
        }
    }

    fn answers_another_chat(&self, holder: MsgId, peer_id: PeerId) -> bool {
        self.find_loaded_message(holder)
            .and_then(|holder| holder.extra.answered.as_ref())
            .is_some_and(|answered| answered.message.peer_id != peer_id)
    }

    /// `Bot::WrapCommandInChat(peer, command, context)`: in a group, a command from a bot's
    /// message gets `@bot` unless it already names one.
    pub(super) fn command_in_chat(
        &self,
        msg_id: MsgId,
        command: &str,
        peer_id: PeerId,
        peer_info: &HistoryPeerInfo,
        backend: &dyn HistoryBackend,
    ) -> String {
        let kind = peer_info.summary.kind;
        let bots = backend
            .as_bots_backend()
            .filter(|_| kind == PeerKind::Group);
        let from_id = self.find_loaded_message(msg_id).map(|m| m.from_id);
        let (Some(bots), Some(from_id)) = (bots, from_id) else {
            return command.to_owned();
        };
        let sender_bot = bots
            .load_bot_chat_for_peer(to_bot_peer(from_id))
            .filter(|s| s.peer_kind == BotPeerKind::Bot)
            .map(|s| s.bot_username);
        let status = bots
            .load_bot_chat_for_peer(to_bot_peer(peer_id))
            .map_or(BotStatus::Unknown, |s| s.peer_bot_status);
        clicked_command_text(kind, command, sender_bot.as_deref(), status)
    }

    /// Sends a command clicked in a message (`HistoryWidget::sendBotCommand` without a reply).
    fn send_bot_command_text(
        &mut self,
        text: String,
        peer_id: PeerId,
        peer_info: &HistoryPeerInfo,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> Option<HistoryAction> {
        let request = SendMessageRequest {
            text: TextWithEntities::simple(text.clone()),
            reply_to: None,
            silent: self.compose.silent_mode,
        };
        match backend.send_message(peer_id, request) {
            Ok(sent) => {
                self.show_sent(sent, peer_info.summary.kind);
                Some(HistoryAction::SendMessage { peer_id, text })
            }
            Err(error) => {
                self.show_send_failure(&error, peer_info.summary.kind, &*backend, now_secs);
                None
            }
        }
    }
}
