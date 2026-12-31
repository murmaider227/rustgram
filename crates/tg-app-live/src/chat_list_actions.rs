//! Mute, archive, pins of chats, read and unread, clearing and deleting chats, blocking: shown at
//! once, sent in the background ([`crate::chat_actions`]).
//!
//! Ports `Data::NotifySettings::update`, `Session::toggleHistoryArchived`,
//! `Window::PeerMenu` pins, `Histories::changeDialogUnreadMark`, `Histories::deleteAllMessages`
//! and `Api::BlockedPeers::block` / `unblock`.

use std::collections::BTreeSet;

use tg_api::RpcClient;
use tg_api::convert::input_peer_for;
use tg_data::{
    ARCHIVE_FOLDER_ID, BlockStatus, ChatFilter, DialogKey, Message, MsgId as DataMsgId,
    PeerBarSettings, PeerId as DataPeerId, Session,
};
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};

use tg_app_core::chat_helpers::backend::ChatHelpersBackend;
use tg_app_core::dialogs::backend::DialogListQuery;
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::history::pending_sends::{BackgroundFailure, ChatAction};
use tg_app_core::notifications::settings::NotifySound;
use tg_app_core::stand_in::types::{FilterId, MsgId, PeerId};
use tg_app_core::user_error::{LimitBoxKind, PinsLimit, PinsPlace};

use crate::chat_actions::{Answer, Change, Lane, Thing, ask_updates};
use crate::convert::{
    from_data_peer, history_messages_ordered, now_unix_i32, to_data_msg, to_data_peer,
};
use crate::dialogs_actions::{build_input_notify_settings, ui_sound_to_tl_and_token};
use crate::media::with_rpc_timeout;
use crate::session::{LIVE_RPC_TIMEOUT, LiveSession, MAIN_FOLDER_ID, data_filter_to_tl};

/// What to do with the messages of a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Removal {
    /// The messages go, the chat stays in the list.
    Clear,
    /// The chat goes too.
    Delete,
}

fn dialog_peer(peer: tl_enums::InputPeer) -> tl_enums::InputDialogPeer {
    tl_enums::InputDialogPeer::InputDialogPeer(tl_types::InputDialogPeer { peer })
}

/// Sends `request` where only its success counts.
async fn ask<R>(live: &LiveSession, request: R) -> Result<Answer, String>
where
    R: tg_tl::RemoteCall + Send + Sync,
{
    let answer = live.runtime().rpc().invoke(&request).await;
    answer.map(|_| Answer::Done).map_err(|e| e.to_string())
}

fn pinned_order(session: &Session, archived: bool) -> Vec<DialogKey> {
    let list = if archived {
        &session.archive().chats_list
    } else {
        session.main_list()
    };
    list.pinned().order().to_vec()
}

/// `FindWastedPin`: a pinned group that became a supergroup and is not in the list any more.
fn wasted_pin(session: &Session, archived: bool) -> Option<DataPeerId> {
    pinned_order(session, archived).into_iter().find_map(|key| {
        let DialogKey::History(peer) = key else {
            return None;
        };
        let chat = session.peer(peer)?.as_chat()?;
        let is_shown = session.history(peer).is_some_and(|h| h.in_chat_list);
        (chat.is_deactivated() && !is_shown).then_some(peer)
    })
}

/// Puts `key` at `place` among the pinned chats, or takes it from them.
fn put_pin(session: &mut Session, key: DialogKey, archived: bool, place: Option<usize>) {
    let mut order = pinned_order(session, archived);
    let now = order.iter().position(|&k| k == key);
    if now == place {
        return;
    }
    order.retain(|&k| k != key);
    match place {
        Some(place) => {
            order.insert(place.min(order.len()), key);
            session.apply_pinned_list(0, archived, order);
        }
        None => session.set_pinned(key, 0, false),
    }
}

/// `now` with the change that made `to` out of `from`. What somebody else added or took away
/// since `from` stays so.
pub(crate) fn changed<T: Copy + PartialEq>(from: &[T], to: &[T], now: &[T]) -> Vec<T> {
    if from == to {
        return now.to_vec();
    }
    let ours = to.iter().filter(|x| now.contains(x) || !from.contains(x));
    let theirs = now.iter().filter(|x| !to.contains(x) && !from.contains(x));
    ours.chain(theirs).copied().collect()
}

fn change_folder(now: &mut ChatFilter, from: &ChatFilter, to: &ChatFilter) {
    let set = |from: &BTreeSet<DataPeerId>, to: &BTreeSet<_>, now: &BTreeSet<_>| {
        let list = |set: &BTreeSet<_>| set.iter().copied().collect::<Vec<_>>();
        changed(&list(from), &list(to), &list(now))
            .into_iter()
            .collect()
    };
    now.pinned = changed(&from.pinned, &to.pinned, &now.pinned);
    now.always = set(&from.always, &to.always, &now.always);
    now.never = set(&from.never, &to.never, &now.never);
}

/// `account.updateNotifySettings` of a topic with one value changed and the others as they are.
fn topic_settings_request(
    session: &Session,
    (peer, topic): (DataPeerId, MsgId),
    mute_until: Option<i32>,
    sound: Option<&NotifySound>,
) -> tl_fns::account::UpdateNotifySettings {
    let now = session.forum_topic(peer, to_data_msg(topic));
    let now = now.map(|t| t.notify.clone()).unwrap_or_default();
    let topic = tl_types::InputNotifyForumTopic {
        peer: input_peer_for(session, peer),
        top_msg_id: topic.0,
    };
    tl_fns::account::UpdateNotifySettings {
        peer: tl_enums::InputNotifyPeer::InputNotifyForumTopic(topic),
        settings: build_input_notify_settings(&now, mute_until, sound),
    }
}

impl LiveSession {
    /// `ApiWrap::joinChannel`: the button goes when the server says that the account is in.
    pub(crate) fn join_in_background(&self, peer_id: PeerId) -> Result<(), String> {
        let peer = to_data_peer(peer_id);
        let found = self.read_session(|s| {
            let channel = s.peer(peer)?.as_channel()?;
            let input = tl_types::InputChannel {
                channel_id: channel.common.id.bare() as i64,
                access_hash: channel.access_hash as i64,
            };
            Some((input, !channel.is_broadcast(), channel.am_in()))
        });
        let Some((channel, is_group, am_in)) = found else {
            return Err("Channel not found in session.".to_owned());
        };
        let _screen = self.chat_actions.click();
        let (lane, thing) = (Lane::Chat(peer), Thing::Joined(peer));
        if am_in || self.chat_actions.is_waiting(lane, &thing) {
            return Ok(());
        }
        let request = tl_fns::channels::JoinChannel {
            for_news: false,
            channel: tl_enums::InputChannel::InputChannel(channel),
        };
        let ask = move |live: Self| async move {
            use tl_enums::messages::ChatInviteJoinResult;
            let answer = live.runtime().rpc().invoke(&request).await;
            match answer.map_err(|e| e.to_string())? {
                ChatInviteJoinResult::Ok(ok) => Ok(Answer::Updates(ok.updates)),
                ChatInviteJoinResult::WebView(_) => {
                    let error = tg_api::RpcError::new(400, "JOIN_WEB_VIEW");
                    Err(tg_api::ApiError::Invocation(error.into()).to_string())
                }
            }
        };
        let nothing = |_: &Self| {};
        self.act(Change::new(lane, ChatAction::Join(is_group), nothing, nothing, ask).of(thing));
        Ok(())
    }

    fn notify_settings_changed(&self) {
        if let Ok(mut c) = self.cache.lock() {
            c.notify_settings_version = c.notify_settings_version.wrapping_add(1);
        }
    }

    /// Mutes a chat until `until` (`0`: not muted).
    pub(crate) fn mute_until(&self, peer_id: PeerId, until: i32) {
        let peer = to_data_peer(peer_id);
        let _click = self.chat_actions.click();
        let state = move |s: &Session| {
            let until = s.peer(peer).and_then(|p| p.common().notify.mute_until);
            (until, s.history(peer).is_some_and(|h| h.muted))
        };
        let before = self.read_session(state);
        let show = move |live: &Self, (until, muted): (Option<i32>, bool)| {
            live.write_session(|s| {
                if let Some(peer) = s.peer_mut(peer) {
                    peer.common_mut().notify.mute_until = until;
                }
                s.set_history_muted(peer, muted);
                s.community_mute_changed(peer, now_unix_i32());
            });
            // Topics without settings of their own follow the group.
            live.topics_changed(peer_id);
            live.notify_settings_changed();
        };
        let after = (Some(until), until > now_unix_i32());
        if self.input_peer(peer_id).is_none() {
            show(self, after);
            self.bridge_state().notify_ui();
            return;
        }
        let change = Change::new(
            Lane::Chat(peer),
            ChatAction::Mute,
            move |live| show(live, after),
            move |live| {
                if live.read_session(state) == after {
                    show(live, before);
                }
            },
            move |live| async move { live.ask_notify_settings(peer, Some(until), None).await },
        );
        self.act(change.of(Thing::Muted(peer)).shown_again());
    }

    /// Mutes a topic until `until`; `0` lets it sound again, in a muted group, too.
    pub(crate) fn mute_topic_until(
        &self,
        peer_id: PeerId,
        topic: MsgId,
        until: i32,
    ) -> Result<(), String> {
        let (peer, root) = (to_data_peer(peer_id), to_data_msg(topic));
        let state = move |s: &Session| {
            s.forum_topic(peer, root)
                .map(|t| (t.notify.mute_until, t.muted))
        };
        let Some(before) = self.read_session(state) else {
            return Err("Topic not found.".to_owned());
        };
        let _click = self.chat_actions.click();
        let show = move |live: &Self, (until, muted): (Option<i32>, bool)| {
            live.write_session(|s| s.set_topic_muted(peer, root, until, muted));
            live.topics_changed(peer_id);
            live.notify_settings_changed();
        };
        let after = (Some(until), until > now_unix_i32());
        let change = Change::new(
            Lane::Chat(peer),
            ChatAction::Mute,
            move |live| show(live, after),
            move |live| {
                if live.read_session(state) == Some(after) {
                    show(live, before);
                }
            },
            move |live| async move {
                let request = {
                    let session = live.runtime().session().read().await;
                    topic_settings_request(&session, (peer, topic), Some(until), None)
                };
                ask(&live, request).await
            },
        );
        self.act(change.of(Thing::TopicMuted(peer, topic)).shown_again());
        Ok(())
    }

    /// Mutes a chat for ever, or takes that away; returns whether it is muted now.
    pub(crate) fn toggle_muted(&self, peer_id: PeerId) -> bool {
        let muted = crate::dialogs_actions::dialog_mute_until(self, peer_id).is_none();
        self.mute_until(peer_id, if muted { i32::MAX } else { 0 });
        muted
    }

    /// Sets the sound of a chat.
    pub(crate) fn set_chat_sound(&self, peer_id: PeerId, sound: NotifySound) {
        let peer = to_data_peer(peer_id);
        let _click = self.chat_actions.click();
        let state = move |s: &Session| {
            let peer = s.peer(peer);
            peer.and_then(|p| p.common().notify.sound.clone())
        };
        let before = self.read_session(state);
        let (_, after) = ui_sound_to_tl_and_token(&sound);
        let shown = Some(after.clone());
        let show = move |live: &Self, sound: Option<String>| {
            live.write_session(|s| {
                if let Some(peer) = s.peer_mut(peer) {
                    peer.common_mut().notify.sound = sound;
                }
            });
            live.notify_settings_changed();
        };
        let change = Change::new(
            Lane::Chat(peer),
            ChatAction::Sound,
            move |live| show(live, Some(after.clone())),
            move |live| {
                if live.read_session(state) == shown {
                    show(live, before.clone());
                }
            },
            move |live| async move { live.ask_notify_settings(peer, None, Some(sound)).await },
        );
        self.act(change.of(Thing::Sound(peer)).shown_again());
    }

    /// Sets the sound of a topic.
    pub(crate) fn set_topic_sound(&self, peer_id: PeerId, topic: MsgId, sound: NotifySound) {
        let (peer, root) = (to_data_peer(peer_id), to_data_msg(topic));
        let _click = self.chat_actions.click();
        let state = move |s: &Session| {
            let topic = s.forum_topic(peer, root);
            topic.and_then(|t| t.notify.sound.clone())
        };
        let before = self.read_session(state);
        let (_, after) = ui_sound_to_tl_and_token(&sound);
        let shown = Some(after.clone());
        let show = move |live: &Self, sound: Option<String>| {
            live.write_session(|s| s.set_topic_sound(peer, root, sound));
            live.topics_changed(peer_id);
            live.notify_settings_changed();
        };
        let change = Change::new(
            Lane::Chat(peer),
            ChatAction::Sound,
            move |live| show(live, Some(after.clone())),
            move |live| {
                if live.read_session(state) == shown {
                    show(live, before.clone());
                }
            },
            move |live| async move {
                let request = {
                    let session = live.runtime().session().read().await;
                    topic_settings_request(&session, (peer, topic), None, Some(&sound))
                };
                ask(&live, request).await
            },
        );
        self.act(change.of(Thing::TopicSound(peer, topic)).shown_again());
    }

    /// `account.updateNotifySettings` with one value changed and the others as they are now.
    async fn ask_notify_settings(
        &self,
        peer: DataPeerId,
        mute_until: Option<i32>,
        sound: Option<NotifySound>,
    ) -> Result<Answer, String> {
        let request = {
            let session = self.runtime().session().read().await;
            let now = session.peer(peer).map(|p| p.common().notify.clone());
            tl_fns::account::UpdateNotifySettings {
                peer: tl_enums::InputNotifyPeer::InputNotifyPeer(tl_types::InputNotifyPeer {
                    peer: input_peer_for(&session, peer),
                }),
                settings: build_input_notify_settings(
                    &now.unwrap_or_default(),
                    mute_until,
                    sound.as_ref(),
                ),
            }
        };
        ask(self, request).await
    }

    /// Moves a chat into the archive or out of it; returns whether it is there now.
    pub(crate) fn toggle_archived(&self, peer_id: PeerId) -> bool {
        let peer = to_data_peer(peer_id);
        let key = DialogKey::History(peer);
        let _click = self.chat_actions.click();
        let (archived, place) = self.read_session(|s| {
            let archived = s.history(peer).is_some_and(tg_data::History::is_archived);
            let order = pinned_order(s, archived);
            (archived, order.iter().position(|&k| k == key))
        });
        let Some(input_peer) = self.input_peer(peer_id) else {
            return archived;
        };
        let folder = |archived| {
            if archived {
                ARCHIVE_FOLDER_ID
            } else {
                MAIN_FOLDER_ID
            }
        };
        let show = move |live: &Self, archived: bool, place: Option<usize>| {
            live.write_session(|s| {
                s.set_history_folder(peer, archived.then_some(ARCHIVE_FOLDER_ID));
                if place.is_some() {
                    put_pin(s, key, archived, place);
                }
            });
        };
        let request = tl_fns::folders::EditPeerFolders {
            folder_peers: vec![tl_enums::InputFolderPeer::InputFolderPeer(
                tl_types::InputFolderPeer {
                    peer: input_peer,
                    folder_id: folder(!archived),
                },
            )],
        };
        let change = Change::new(
            Lane::ChatList,
            ChatAction::Archive,
            move |live| show(live, !archived, None),
            move |live| {
                let is_archived = |s: &Session| {
                    let history = s.history(peer);
                    history.is_some_and(tg_data::History::is_archived)
                };
                if live.read_session(is_archived) != archived {
                    show(live, archived, place);
                }
            },
            move |live| ask_updates(live, request),
        );
        self.act(change.of(Thing::Archived(peer)));
        !archived
    }

    /// The box to show instead of pinning `chats` in `list` (`PinnedLimitReached`, `Selection::pin`).
    pub(crate) fn pins_refused(
        &self,
        chats: &[PeerId],
        list: DialogListQuery,
    ) -> Option<LimitBoxKind> {
        let (place, more, taken) = self.read_session(|s| match list {
            DialogListQuery::Filter(folder) if folder != FilterId::ALL => {
                let folder = s.filters().get(folder.0)?;
                let is_new = |&&peer: &&PeerId| !folder.always.contains(&to_data_peer(peer));
                let more = chats.iter().filter(is_new).count();
                Some((PinsPlace::ChatFolder, more, folder.always.len()))
            }
            list => {
                let archived = list == DialogListQuery::Archive;
                let order = pinned_order(s, archived);
                let is_new =
                    |&&peer: &&PeerId| !order.contains(&DialogKey::History(to_data_peer(peer)));
                let more = chats.iter().filter(is_new).count();
                let wasted = usize::from(chats.len() == 1 && wasted_pin(s, archived).is_some());
                let place = if archived {
                    PinsPlace::Archive
                } else {
                    PinsPlace::Main
                };
                Some((place, more, order.len() - wasted))
            }
        })?;
        let config = |key: &str, default| self.config_number(key, f64::from(default)) as i32;
        PinsLimit::new(place, taken, config).refusal(more, self.is_premium())
    }

    /// [`Self::toggle_chat_pin`]; a group that is no more gives its place when there is none left.
    pub(crate) fn toggle_pin_for_wasted(&self, peer_id: PeerId, archived: bool) -> bool {
        let key = DialogKey::History(to_data_peer(peer_id));
        let (is_new, taken, wasted) = self.read_session(|s| {
            let order = pinned_order(s, archived);
            (!order.contains(&key), order.len(), wasted_pin(s, archived))
        });
        if let Some(wasted) = wasted.filter(|_| is_new) {
            let place = if archived {
                PinsPlace::Archive
            } else {
                PinsPlace::Main
            };
            let config = |key: &str, default| self.config_number(key, f64::from(default)) as i32;
            let limit = PinsLimit::new(place, taken, config);
            if limit.refusal(1, self.is_premium()).is_some() {
                self.toggle_chat_pin(from_data_peer(wasted), archived);
            }
        }
        self.toggle_chat_pin(peer_id, archived)
    }

    /// Pins a chat in the main list or the archive, or unpins it; returns whether it is pinned now.
    pub(crate) fn toggle_chat_pin(&self, peer_id: PeerId, archived: bool) -> bool {
        let peer = to_data_peer(peer_id);
        let key = DialogKey::History(peer);
        let _click = self.chat_actions.click();
        let place = self.read_session(|s| {
            let order = pinned_order(s, archived);
            order.iter().position(|&k| k == key)
        });
        let pinned = place.is_none();
        let Some(input_peer) = self.input_peer(peer_id) else {
            return !pinned;
        };
        let request = tl_fns::messages::ToggleDialogPin {
            pinned,
            peer: dialog_peer(input_peer),
        };
        let show = move |live: &Self, place: Option<usize>| {
            live.write_session(|s| put_pin(s, key, archived, place));
        };
        let change = Change::new(
            Lane::ChatList,
            ChatAction::PinChat,
            move |live| show(live, pinned.then_some(0)),
            move |live| {
                if live.read_session(|s| pinned_order(s, archived).contains(&key)) == pinned {
                    show(live, place);
                }
            },
            move |live| async move { ask(&live, request).await },
        );
        self.act(change.of(Thing::ChatPinned(peer)));
        pinned
    }

    /// Changes the order of the pinned chats of the main list or the archive.
    pub(crate) fn order_chat_pins(&self, archived: bool, from: usize, to: usize) -> bool {
        let _click = self.chat_actions.click();
        let before = self.read_session(|s| pinned_order(s, archived));
        if from >= before.len() || to >= before.len() {
            return false;
        }
        let mut after = before.clone();
        let moved = after.remove(from);
        after.insert(to, moved);
        let show = move |live: &Self, from: &[DialogKey], to: &[DialogKey]| {
            live.write_session(|s| {
                // Chats that were pinned or unpinned meanwhile stay so.
                let order = changed(from, to, &pinned_order(s, archived));
                s.apply_pinned_list(0, archived, order);
            });
        };
        let back = (after.clone(), before.clone());
        let change = Change::new(
            Lane::ChatList,
            ChatAction::OrderPins,
            move |live| show(live, &before, &after),
            move |live| show(live, &back.0, &back.1),
            move |live| async move {
                // The request unpins every chat it does not name, and pins those it does.
                let order = {
                    let session = live.runtime().session().read().await;
                    let input = |key: &DialogKey| match *key {
                        DialogKey::History(peer) => match input_peer_for(&session, peer) {
                            tl_enums::InputPeer::Empty => None,
                            peer => Some(dialog_peer(peer)),
                        },
                        DialogKey::Folder(folder_id) => Some(tl_enums::InputDialogPeer::Folder(
                            tl_types::InputDialogPeerFolder { folder_id },
                        )),
                        DialogKey::ForumTopic { .. } | DialogKey::SavedSublist { .. } => None,
                    };
                    let now = pinned_order(&session, archived);
                    now.iter().filter_map(input).collect()
                };
                let request = tl_fns::messages::ReorderPinnedDialogs {
                    force: true,
                    folder_id: if archived {
                        ARCHIVE_FOLDER_ID
                    } else {
                        MAIN_FOLDER_ID
                    },
                    order,
                };
                ask(&live, request).await
            },
        );
        let change = change.of(Thing::PinOrder(archived));
        self.act(change.sends_the_screen());
        true
    }

    /// Changes the chats of a folder and their pins; `false` when it is not there.
    pub(crate) fn edit_folder(
        &self,
        filter_id: FilterId,
        action: ChatAction,
        edit: impl FnOnce(&mut ChatFilter),
    ) -> bool {
        let _click = self.chat_actions.click();
        let Some(before) = self.read_session(|s| s.filters().get(filter_id.0).cloned()) else {
            return false;
        };
        let mut after = before.clone();
        edit(&mut after);
        let show = move |live: &Self, from: &ChatFilter, to: &ChatFilter| {
            live.write_session(|s| {
                if let Some(mut now) = s.filters().get(filter_id.0).cloned() {
                    change_folder(&mut now, from, to);
                    s.set_filter(now);
                }
            });
        };
        let back = (after.clone(), before.clone());
        let change = Change::new(
            Lane::ChatList,
            action,
            move |live| show(live, &before, &after),
            move |live| show(live, &back.0, &back.1),
            move |live| async move { live.ask_folder(filter_id.0).await },
        );
        let change = change.of(Thing::Folder(filter_id.0));
        self.act(change.sends_the_screen().shown_again());
        true
    }

    /// Changes the pinned chats of a folder: they are part of the folder itself.
    pub(crate) fn edit_folder_pins(
        &self,
        filter_id: FilterId,
        edit: impl FnOnce(&mut Vec<DataPeerId>),
    ) -> bool {
        self.edit_folder(filter_id, ChatAction::PinChat, |folder| {
            edit(&mut folder.pinned);
        })
    }

    /// Sends a folder as it is now (`messages.updateDialogFilter`).
    async fn ask_folder(&self, filter_id: i32) -> Result<Answer, String> {
        let filter = {
            let session = self.runtime().session().read().await;
            session.filters().get(filter_id).cloned()
        };
        let filter = filter.ok_or_else(|| "The folder is gone.".to_owned())?;
        let request = tl_fns::messages::UpdateDialogFilter {
            id: filter_id,
            filter: Some(self.folder_to_send(&filter).await?),
        };
        ask(self, request).await
    }

    /// A folder as the server takes it, with all of its chats.
    pub(crate) async fn folder_to_send(
        &self,
        filter: &ChatFilter,
    ) -> Result<tl_enums::DialogFilter, String> {
        let (mut folder, all_known) = {
            let session = self.runtime().session().read().await;
            let known = |filter: &ChatFilter| {
                let mut chats = filter
                    .always
                    .iter()
                    .chain(&filter.never)
                    .chain(&filter.pinned);
                chats.all(|&peer| session.peer(peer).is_some())
            };
            (data_filter_to_tl(filter, &session), known(filter))
        };
        // Chats that are not loaded yet have no access hash here, and the request replaces the
        // whole folder: take their addresses from the folder of the server.
        if !all_known {
            let there = self.runtime().rpc();
            let there = there.invoke(&tl_fns::messages::GetDialogFilters {}).await;
            let tl_enums::messages::DialogFilters::DialogFilters(there) =
                there.map_err(|e| e.to_string())?;
            crate::session::fill_folder_peers(filter.id, &mut folder, &there.filters);
        }
        Ok(folder)
    }

    /// Changes the order of the folders.
    pub(crate) fn order_folders(&self, after: Vec<i32>) {
        let _click = self.chat_actions.click();
        let order = |s: &Session| s.filters().list().iter().map(|f| f.id).collect::<Vec<_>>();
        let before = self.read_session(order);
        let show = |live: &Self, order: &[i32]| live.write_session(|s| s.apply_filter_order(order));
        let change = Change::new(
            Lane::ChatList,
            ChatAction::Folder,
            move |live| show(live, &after),
            move |live| show(live, &before),
            move |live| async move {
                let session = live.runtime().session();
                let order = order(&*session.read().await);
                ask(&live, tl_fns::messages::UpdateDialogFiltersOrder { order }).await
            },
        );
        self.act(change.of(Thing::FolderOrder).sends_the_screen());
    }

    /// Marks a chat as unread, or takes the mark away. The request goes through the queue of the
    /// read receipts: read and unread reach the server in the order they were clicked.
    pub(crate) fn set_unread_mark(&self, peer_id: PeerId, unread: bool) {
        let peer = to_data_peer(peer_id);
        let Some(input_peer) = self.input_peer(peer_id) else {
            return;
        };
        let _click = self.chat_actions.click();
        let before = self.read_session(|s| s.history(peer).is_some_and(|h| h.unread_mark));
        let request = tl_fns::messages::MarkDialogUnread {
            unread,
            parent_peer: None,
            peer: dialog_peer(input_peer),
        };
        let show = move |live: &Self, unread: bool| {
            live.write_session(|s| s.set_history_unread_mark(peer, unread));
        };
        let change = Change::new(
            Lane::Chat(peer),
            ChatAction::MarkUnread(unread),
            move |live| show(live, unread),
            move |live| {
                let now = |s: &Session| s.history(peer).is_some_and(|h| h.unread_mark);
                if live.read_session(now) == unread {
                    show(live, before);
                }
            },
            move |live| async move {
                let (told, answer) = tokio::sync::oneshot::channel();
                live.queue_background_rpc_result(request, move |result| {
                    let _ = told.send(result.map(|_| Answer::Done));
                });
                let closing = || Err("The application is closing.".to_owned());
                answer.await.unwrap_or_else(|_| closing())
            },
        );
        // It waits for the read receipts before it, each with a time limit of its own. A chat that
        // was read stays read, like the receipts themselves.
        let change = change.of(Thing::UnreadMark(peer)).in_parts();
        self.act(change.stays(!unread));
    }

    /// Clears or deletes a chat. `ask` gets the newest message to delete.
    pub(crate) fn remove_chat<F>(
        &self,
        peer_id: PeerId,
        removal: Removal,
        ask: impl FnOnce(Self, i32) -> F + Send + 'static,
    ) where
        F: Future<Output = Result<Answer, String>> + Send + 'static,
    {
        struct Before {
            messages: Vec<Message>,
            unread: Option<i32>,
            unread_mark: bool,
            in_chat_list: bool,
            pinned: crate::removal_hold::PinPlaces,
        }
        let peer = to_data_peer(peer_id);
        let _click = self.chat_actions.click();
        // The same click again, while the server is asked.
        let in_list = self.read_session(|s| s.history(peer).is_some_and(|h| h.in_chat_list));
        if (removal == Removal::Clear || !in_list)
            && self
                .chat_actions
                .is_waiting(Lane::Chat(peer), &Thing::Removed(peer))
        {
            return;
        }
        // Of several chats that go together the others are gone already.
        let held_pins = self
            .removal_hold
            .as_ref()
            .and_then(|hold| hold.pins_of(peer));
        let (newest, before) = self.read_session(|s| {
            let history = s.history(peer);
            let newest = history
                .and_then(|h| h.top_message_id.or_else(|| h.loaded_ranges.max_id()))
                .unwrap_or(DataMsgId::ZERO);
            let messages = history_messages_ordered(s, peer).into_iter().cloned();
            let before = Before {
                messages: messages.collect(),
                unread: history.and_then(|h| h.unread_count),
                unread_mark: history.is_some_and(|h| h.unread_mark),
                in_chat_list: history.is_some_and(|h| h.in_chat_list),
                pinned: held_pins.unwrap_or_else(|| s.pinned_places(peer)),
            };
            (newest, before)
        });
        // What came after the click stays on the server, and the chat with a person with it. A
        // group or channel that was left goes with everything.
        let newer = move |s: &Session| {
            let read = s
                .history(peer)
                .map_or(DataMsgId::ZERO, |h| h.inbox_read_till_id());
            let newer = history_messages_ordered(s, peer).into_iter();
            let newer = newer.filter(|m| m.id > newest && !m.id.is_client());
            newer.fold((false, 0), |(_, unread), m| {
                let counts = m.id > read && (!m.is_outgoing() || m.is_post());
                (true, unread + i32::from(counts))
            })
        };
        let show = move |live: &Self| {
            live.write_session(|s| {
                let old = history_messages_ordered(s, peer).into_iter().map(|m| m.id);
                let old: Vec<_> = old.filter(|&id| id <= newest || id.is_client()).collect();
                s.delete_messages(peer, &old);
                let (stays, unread) = newer(s);
                s.set_history_unread_count(peer, unread);
                s.set_history_unread_mark(peer, false);
                if removal == Removal::Delete && !(stays && peer.is_user()) {
                    if let Some(history) = s.history_mut(peer) {
                        history.in_chat_list = false;
                    }
                    s.unpin_everywhere(peer);
                    s.sync_dialog_lists(peer);
                }
            });
        };
        let action = match removal {
            Removal::Clear => ChatAction::ClearHistory,
            Removal::Delete => ChatAction::DeleteChat,
        };
        let top = i32::try_from(newest.0).unwrap_or(0);
        let hold = self.removal_hold.clone();
        let change = Change::new(
            Lane::Chat(peer),
            action,
            show,
            move |live| {
                live.write_session(|s| {
                    let (_, unread) = newer(s);
                    s.restore_messages(before.messages.clone());
                    if let Some(history) = s.history_mut(peer) {
                        history.unread_count = before.unread.map(|before| before + unread);
                        history.unread_mark = before.unread_mark;
                        history.in_chat_list |= before.in_chat_list;
                    }
                    s.pin_back(peer, &before.pinned);
                    s.sync_dialog_lists(peer);
                });
                live.bridge_state().record_reload(peer);
            },
            move |live| async move {
                if let Some(hold) = hold
                    && !hold.wait().await
                {
                    return Err(crate::removal_hold::TAKEN_BACK.to_owned());
                }
                ask(live, top).await
            },
        );
        // Messages the server told of again while it was asked go with the answer.
        self.act(change.of(Thing::Removed(peer)).in_parts().shown_again());
    }

    /// `ApiWrap::clearHistory`.
    pub(crate) fn clear_chat(&self, peer_id: PeerId, revoke: bool) -> Result<(), String> {
        let peer = to_data_peer(peer_id);
        if let Some(channel) = self.input_channel(peer_id) {
            self.remove_chat(peer_id, Removal::Clear, move |live, max_id| {
                let request = tl_fns::channels::DeleteHistory {
                    for_everyone: revoke,
                    channel,
                    max_id,
                };
                async move { in_time(ask_updates(live, request)).await }
            });
        } else if let Some(input_peer) = self.input_peer(peer_id) {
            self.remove_chat(peer_id, Removal::Clear, move |live, max_id| {
                let request = delete_history(input_peer, max_id, true, revoke);
                async move { live.ask_in_parts(peer, request, PARTS).await }
            });
        } else {
            return Err("Peer not found in session.".to_owned());
        }
        Ok(())
    }

    /// `ApiWrap::deleteConversation`: leaves a group or channel, deletes one the account created
    /// when `revoke` says so, and deletes the messages of a chat with a person.
    pub(crate) fn delete_whole_chat(&self, peer_id: PeerId, revoke: bool) -> Result<(), String> {
        let peer = to_data_peer(peer_id);
        let (creator, basic_group, left) = self.read_session(|s| match s.peer(peer) {
            // `Histories::deleteAllMessages`: `channel->canDelete()` deletes channels too.
            Some(tg_data::Peer::Channel(channel)) => (channel.am_creator(), None, false),
            Some(tg_data::Peer::Chat(chat)) => (
                chat.am_creator(),
                peer.to_chat().map(tg_data::ChatId::to_tl),
                chat.have_left(),
            ),
            _ => (false, None, false),
        });
        if let Some(channel) = self.input_channel(peer_id) {
            // Asked now: a deleted group does not say where it came from.
            let was = HistoryBackend::migrated_from(self, peer_id);
            self.remove_chat(peer_id, Removal::Delete, move |live, _| async move {
                if revoke && creator {
                    let request = tl_fns::channels::DeleteChannel { channel };
                    let deleted = in_time(ask_updates(live.clone(), request)).await?;
                    if let Some(was) = was {
                        // Only now: a group with too many members is not deleted, and its old
                        // messages would be gone for everyone. The click waits for this answer.
                        tokio::task::spawn_blocking(move || {
                            if let Err(error) = live.clear_chat(was, revoke) {
                                tracing::debug!(%error, "the messages of the old group stay");
                            }
                        });
                    }
                    Ok(deleted)
                } else {
                    let request = tl_fns::channels::LeaveChannel { channel };
                    in_time(ask_updates(live, request)).await
                }
            });
            return Ok(());
        }
        let Some(input_peer) = self.input_peer(peer_id) else {
            return Err("Peer not found in session for delete_chat.".to_owned());
        };
        self.remove_chat(peer_id, Removal::Delete, move |live, max_id| async move {
            let Some(chat_id) = basic_group else {
                let request = delete_history(input_peer, max_id, false, revoke);
                return live.ask_in_parts(peer, request, PARTS).await;
            };
            if revoke && creator {
                let request = tl_fns::messages::DeleteChat { chat_id };
                return in_time(ask(&live, request)).await;
            }
            let mut updates = None;
            if !left {
                let request = tl_fns::messages::DeleteChatUser {
                    revoke_history: revoke,
                    chat_id,
                    user_id: tl_enums::InputUser::Self_,
                };
                if let Answer::Updates(left) = in_time(ask_updates(live.clone(), request)).await? {
                    let applied = live.runtime().apply_updates(left.clone()).await;
                    if let Err(error) = applied {
                        tracing::debug!(%error, "the updates of leaving were not applied");
                    }
                    updates = Some(left);
                }
            }
            let request = delete_history(input_peer, max_id, false, revoke);
            live.ask_in_parts(peer, request, PARTS).await?;
            Ok(Answer::Applied(updates))
        });
        Ok(())
    }

    fn show_blocked(&self, peer: DataPeerId, status: BlockStatus) {
        self.write_session(|s| {
            if let Some(peer) = s.peer_mut(peer) {
                peer.common_mut().block_status = status;
            }
        });
        if let Ok(mut c) = self.cache.lock() {
            c.invalidate_blocked_users();
        }
    }

    /// Blocks or unblocks; `next` goes out when the server did it.
    pub(crate) fn set_blocked(
        &self,
        peer_id: PeerId,
        blocked: bool,
        next: Option<tl_fns::messages::SendMessage>,
    ) -> Result<(), String> {
        let peer = to_data_peer(peer_id);
        let Some(id) = self.input_peer(peer_id) else {
            return Err("Peer not found.".to_owned());
        };
        let _click = self.chat_actions.click();
        let before = self.read_session(|s| s.peer(peer).map(|p| p.common().block_status));
        let status = if blocked {
            BlockStatus::Blocked
        } else {
            BlockStatus::NotBlocked
        };
        let change = Change::new(
            Lane::Chat(peer),
            ChatAction::Block(blocked),
            move |live| live.show_blocked(peer, status),
            move |live| {
                let now = live.read_session(|s| s.peer(peer).map(|p| p.common().block_status));
                if now == Some(status) {
                    live.show_blocked(peer, before.unwrap_or_default());
                }
            },
            move |live| async move {
                let my_stories_from = false;
                let done = if blocked {
                    let request = tl_fns::contacts::Block {
                        my_stories_from,
                        id,
                    };
                    in_time(ask(&live, request)).await?
                } else {
                    let request = tl_fns::contacts::Unblock {
                        my_stories_from,
                        id,
                    };
                    in_time(ask(&live, request)).await?
                };
                let Some(next) = next else {
                    return Ok(done);
                };
                // The first request was done whatever happens to this one.
                in_time(ask_updates(live.clone(), next))
                    .await
                    .or_else(|error| {
                        let action = ChatAction::StartBot;
                        let failure = BackgroundFailure::Action { action, error };
                        live.background_failures.add(failure);
                        Ok(done)
                    })
            },
        );
        self.act(change.of(Thing::Blocked(peer)).in_parts().shown_again());
        Ok(())
    }

    /// `messages.reportSpam`: the bar that offers it goes at once.
    pub(crate) fn report_chat_as_spam(&self, peer_id: PeerId) -> Result<(), String> {
        let id = to_data_peer(peer_id);
        let Some(peer) = self.input_peer(peer_id) else {
            return Err("Peer not found.".to_owned());
        };
        let _click = self.chat_actions.click();
        let before = self.read_session(|s| s.peer(id).map(|p| p.common().bar_settings));
        let show = move |live: &Self, bar: PeerBarSettings| {
            live.write_session(|s| {
                if let Some(peer) = s.peer_mut(id) {
                    peer.common_mut().bar_settings = bar;
                }
            });
        };
        let request = tl_fns::messages::ReportSpam { peer };
        self.act(Change::new(
            Lane::Chat(id),
            ChatAction::ReportSpam,
            move |live| show(live, PeerBarSettings::empty()),
            move |live| show(live, before.unwrap_or(PeerBarSettings::empty())),
            move |live| async move { ask(&live, request).await },
        ));
        Ok(())
    }
}

const PARTS: usize = tg_api::DELETE_HISTORY_RETRY_LIMIT;

/// One request of several, with the usual time limit.
async fn in_time(ask: impl Future<Output = Result<Answer, String>>) -> Result<Answer, String> {
    with_rpc_timeout(LIVE_RPC_TIMEOUT, ask).await
}

const fn delete_history(
    peer: tl_enums::InputPeer,
    max_id: i32,
    just_clear: bool,
    revoke: bool,
) -> tl_fns::messages::DeleteHistory {
    tl_fns::messages::DeleteHistory {
        just_clear,
        revoke,
        peer,
        max_id,
        min_date: None,
        max_date: None,
    }
}
