//! Votes, reactions, pins and checklists: shown at once, sent in the background
//! ([`crate::chat_actions`]).
//!
//! Ports `Api::Polls::sendVotes` (`api/api_polls.cpp`), `Data::Reactions::send` and `sendPaid`
//! (`data/data_message_reactions.cpp`), `Window::ToggleMessagePinned` and
//! `Api::TodoLists::toggleCompletion` / `add` (`api/api_todo_lists.cpp`).

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError};

use tg_api::RpcClient;
use tg_data::{
    FullMsgId as DataFullMsgId, MessageContent, MessageFlags, MessageMedia, MessageReactionCount,
    PollData, ReactionId, RecentReactor, Session, TodoCompletionData, TodoItemData, TodoListData,
};
use tg_tl::{enums as tl_enums, functions as tl_fns};

use tg_app_core::core_types::dto::todo::TodoItemInput;
use tg_app_core::history::backend::HistoryMessage;
use tg_app_core::history::pending_sends::ChatAction;
use tg_app_core::stand_in::types::{MsgId, PeerId};

use crate::chat_actions::{Answer, Change, Lane, Thing, ask_updates};
use crate::compose_extras::reaction_data_to_tl;
use crate::convert::{
    message_to_history_message, now_unix_i32, stored_messages_ordered, to_data_msg, to_data_peer,
    ui_text_to_data_text,
};
use crate::media::with_rpc_timeout;
use crate::session::{LIVE_RPC_TIMEOUT, LiveSession};

/// Most parts of a request that does its work in parts.
pub(crate) const MOST_PARTS: usize = 64;

fn full_id(peer_id: PeerId, msg_id: MsgId) -> DataFullMsgId {
    DataFullMsgId::new(to_data_peer(peer_id), to_data_msg(msg_id))
}

fn poll_of(session: &Session, id: DataFullMsgId) -> Option<&PollData> {
    match session.message(id)?.media()? {
        MessageMedia::Poll(poll) => Some(poll),
        _ => None,
    }
}

fn change_poll(session: &mut Session, id: DataFullMsgId, change: impl FnOnce(&mut PollData)) {
    if let Some(message) = session.message_mut(id)
        && let MessageContent::Regular {
            media: MessageMedia::Poll(poll),
            ..
        } = &mut message.content
    {
        change(poll);
    }
}

fn change_checklist(
    session: &mut Session,
    id: DataFullMsgId,
    change: impl FnOnce(&mut TodoListData),
) {
    if let Some(message) = session.message_mut(id)
        && let MessageContent::Regular {
            media: MessageMedia::TodoList(list),
            ..
        } = &mut message.content
    {
        change(list);
    }
}

/// Makes `options` the own vote and counts it.
fn set_own_vote(poll: &mut PollData, options: &[Vec<u8>]) {
    let voted = poll.results.results.iter().any(|r| r.chosen);
    for result in &mut poll.results.results {
        let chosen = options.contains(&result.option);
        if chosen != result.chosen {
            result.chosen = chosen;
            result.voters = (result.voters + if chosen { 1 } else { -1 }).max(0);
        }
    }
    let votes = poll.results.results.iter().any(|r| r.chosen);
    if voted != votes
        && let Some(total) = &mut poll.results.total_voters
    {
        *total = (*total + if votes { 1 } else { -1 }).max(0);
    }
}

/// The own reactions of a message in their order, without the paid one.
pub(crate) fn own_reactions(session: &Session, id: DataFullMsgId) -> Vec<ReactionId> {
    let Some(reactions) = session.message(id).and_then(|m| m.reactions.as_ref()) else {
        return Vec::new();
    };
    let mut chosen: Vec<_> = reactions
        .results
        .iter()
        .filter(|r| r.id != ReactionId::Paid)
        .filter_map(|r| Some((r.chosen_order?, r.id.clone())))
        .collect();
    chosen.sort_by_key(|(order, _)| *order);
    chosen.into_iter().map(|(_, id)| id).collect()
}

/// Makes `chosen` the own reactions of a message; those of others stay as they are.
fn set_own_reactions(session: &mut Session, id: DataFullMsgId, chosen: &[ReactionId]) {
    let own_peer = session.self_peer_id();
    let Some(message) = session.message_mut(id) else {
        return;
    };
    let reactions = message.reactions.get_or_insert_default();
    for result in &mut reactions.results {
        if result.id == ReactionId::Paid {
            continue;
        }
        let order = chosen.iter().position(|c| *c == result.id);
        match (result.chosen_order.is_some(), order.is_some()) {
            (false, true) => result.count = result.count.saturating_add(1),
            (true, false) => result.count = result.count.saturating_sub(1),
            _ => {}
        }
        result.chosen_order = order.map(|at| at as i32);
    }
    for (at, id) in chosen.iter().enumerate() {
        if !reactions.results.iter().any(|r| r.id == *id) {
            reactions.results.push(MessageReactionCount {
                id: id.clone(),
                count: 1,
                chosen_order: Some(at as i32),
            });
        }
    }
    reactions.results.retain(|r| r.count > 0);
    let recent = &mut reactions.recent_reactors;
    recent.retain(|r| {
        r.peer_id != own_peer || r.reaction == ReactionId::Paid || chosen.contains(&r.reaction)
    });
    for id in chosen {
        let listed = |r: &RecentReactor| r.peer_id == own_peer && r.reaction == *id;
        if !recent.iter().any(listed) {
            recent.push(RecentReactor {
                peer_id: own_peer,
                reaction: id.clone(),
                date: now_unix_i32(),
                unread: false,
                my: true,
            });
        }
    }
}

/// The Stars on a message while payments for it have no answer.
#[derive(Default)]
pub(crate) struct PaidShown {
    /// How many were last put on screen.
    count: i32,
    /// How often the server told the number since: it does not know of payments without an answer.
    told: u64,
    /// Whether the server says that some are of this account.
    own: bool,
    /// Payments without an answer.
    waiting: usize,
}

/// How many Stars the message has, and whether some are of this account.
fn paid_count(session: &Session, id: DataFullMsgId) -> (i32, bool) {
    let reactions = session.message(id).and_then(|m| m.reactions.as_ref());
    let paid = reactions.and_then(|r| r.results.iter().find(|r| r.id == ReactionId::Paid));
    paid.map_or((0, false), |r| (r.count, r.is_chosen()))
}

fn set_paid_count(session: &mut Session, id: DataFullMsgId, count: i32, own: bool) {
    let Some(message) = session.message_mut(id) else {
        return;
    };
    let results = &mut message.reactions.get_or_insert_default().results;
    results.retain(|r| r.id != ReactionId::Paid);
    if count > 0 {
        let paid = MessageReactionCount {
            id: ReactionId::Paid,
            count,
            chosen_order: own.then_some(0),
        };
        results.insert(0, paid);
    }
}

impl LiveSession {
    /// The message as it is on screen now.
    fn shown_message(&self, id: DataFullMsgId) -> Option<HistoryMessage> {
        self.read_session(|s| s.message(id).map(|m| message_to_history_message(s, m)))
    }

    /// Changes what is on screen of a message.
    fn show_in_message(&self, id: DataFullMsgId, change: impl FnOnce(&mut Session) + Send) {
        self.write_session(change);
        self.message_changed(id);
    }

    /// `Api::Polls::sendVotes`: the clicked answers show that the vote is on its way; the results
    /// come with the answer.
    pub(crate) fn vote_in_poll(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        option_indices: &[usize],
    ) -> Result<(), String> {
        let id = full_id(peer_id, msg_id);
        let Some(peer) = self.input_peer(peer_id) else {
            return Err("Peer not found.".to_owned());
        };
        let _click = self.chat_actions.click();
        let Some((options, quiz)) = self.read_session(|s| {
            let poll = poll_of(s, id)?;
            let answers = option_indices.iter().filter_map(|&at| poll.answers.get(at));
            let options: Vec<Vec<u8>> = answers.map(|a| a.option.clone()).collect();
            Some((options, poll.quiz))
        }) else {
            return Err("Poll message not found in session.".to_owned());
        };
        // An empty list would take the vote back.
        if options.is_empty() {
            return Err("The poll has no such answer.".to_owned());
        }
        // The first answer to a quiz counts.
        if quiz && self.is_waiting(&Thing::Vote(id)) {
            return Ok(());
        }
        let request = tl_fns::messages::SendVote {
            peer,
            msg_id: msg_id.0,
            options: options.clone(),
        };
        let sending = move |live: &Self, options: Vec<Vec<u8>>| {
            live.show_in_message(id, |s| change_poll(s, id, |poll| poll.sending = options));
        };
        let change = Change::new(
            Lane::Chat(id.peer),
            ChatAction::Vote,
            move |live| sending(live, options.clone()),
            move |live| sending(live, Vec::new()),
            move |live| ask_updates(live, request),
        );
        // The answers of a vote that is still to be sent stay marked.
        self.act(change.of(Thing::Vote(id)).then(move |live, _| {
            if !live.is_waiting(&Thing::Vote(id)) {
                sending(live, Vec::new());
            }
        }));
        Ok(())
    }

    /// Whether a change of `thing` waits for the server.
    fn is_waiting(&self, thing: &Thing) -> bool {
        thing.message().is_some_and(|id| {
            let lane = Lane::Chat(id.peer);
            self.chat_actions.is_waiting(lane, thing)
        })
    }

    /// Takes the own vote back.
    pub(crate) fn retract_vote(&self, peer_id: PeerId, msg_id: MsgId) -> Result<(), String> {
        let id = full_id(peer_id, msg_id);
        let Some(peer) = self.input_peer(peer_id) else {
            return Err("Peer not found in session.".to_owned());
        };
        let _click = self.chat_actions.click();
        let poll = self.read_session(|s| {
            let poll = poll_of(s, id)?;
            let chosen = poll.results.results.iter().filter(|r| r.chosen);
            let chosen: Vec<Vec<u8>> = chosen.map(|r| r.option.clone()).collect();
            Some((poll.closed, poll.quiz, chosen))
        });
        let voted = match poll {
            Some((true, ..)) => return Err("Cannot retract vote on a closed poll.".to_owned()),
            Some((_, true, _)) => return Err("Cannot retract vote in quiz mode.".to_owned()),
            Some((.., voted)) => voted,
            None => Vec::new(),
        };
        let request = tl_fns::messages::SendVote {
            peer,
            msg_id: msg_id.0,
            options: Vec::new(),
        };
        let vote = move |live: &Self, options: &[Vec<u8>]| {
            live.show_in_message(id, |s| {
                change_poll(s, id, |poll| {
                    poll.sending.clear();
                    set_own_vote(poll, options);
                });
            });
        };
        let change = Change::new(
            Lane::Chat(id.peer),
            ChatAction::RetractVote,
            move |live| vote(live, &[]),
            move |live| vote(live, &voted),
            move |live| ask_updates(live, request),
        );
        self.act(change.of(Thing::Vote(id)));
        Ok(())
    }

    /// `Api::Polls::close`; `request` is the edit that closes it.
    pub(crate) fn close_poll(&self, id: DataFullMsgId, request: tl_fns::messages::EditMessage) {
        let _click = self.chat_actions.click();
        let closed = move |live: &Self, closed: bool| {
            live.show_in_message(id, |s| change_poll(s, id, |poll| poll.closed = closed));
        };
        let change = Change::new(
            Lane::Chat(id.peer),
            ChatAction::StopPoll,
            move |live| closed(live, true),
            move |live| closed(live, false),
            move |live| ask_edit(live, request),
        );
        self.act(change.of(Thing::PollClosed(id)));
    }

    /// Puts a reaction on a message or takes it away; at most `max` own ones stay.
    pub(crate) fn toggle_own_reaction(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        reaction: ReactionId,
        max: impl FnOnce(&Session) -> usize + Send,
    ) -> Result<(), String> {
        let id = full_id(peer_id, msg_id);
        let Some(peer) = self.input_peer(peer_id) else {
            return Err("Peer not found.".to_owned());
        };
        if reaction == ReactionId::Paid {
            return Err("Stars are not sent like other reactions.".to_owned());
        }
        let _click = self.chat_actions.click();
        let (before, max) = self.read_session(|s| (own_reactions(s, id), max(s)));
        let mut chosen = before.clone();
        if let Some(at) = chosen.iter().position(|c| *c == reaction) {
            chosen.remove(at);
        } else {
            let too_many = (chosen.len() + 1).saturating_sub(max.max(1));
            chosen.drain(..too_many);
            chosen.push(reaction);
        }
        let request = tl_fns::messages::SendReaction {
            big: false,
            add_to_recent: true,
            peer,
            msg_id: msg_id.0,
            reaction: Some(chosen.iter().map(reaction_data_to_tl).collect()),
        };
        let react = move |live: &Self, chosen: &[ReactionId]| {
            live.show_in_message(id, |s| set_own_reactions(s, id, chosen));
        };
        let shown = chosen.clone();
        let change = Change::new(
            Lane::Chat(id.peer),
            ChatAction::Reaction,
            move |live| react(live, &chosen),
            move |live| {
                if live.read_session(|s| own_reactions(s, id)) == shown {
                    react(live, &before);
                }
            },
            move |live| ask_updates(live, request),
        );
        self.act(change.of(Thing::Reactions(id)));
        Ok(())
    }

    /// `Data::Reactions::sendPaid`: every click pays, so none replaces another. `ask` sends
    /// `request` and reads the new balance; `refund` puts the Stars back on the shown balance.
    pub(crate) fn react_with_stars<F>(
        &self,
        id: DataFullMsgId,
        stars: i32,
        refund: impl Fn(&Self) + Send + Sync + 'static,
        ask: impl FnOnce(Self) -> F + Send + 'static,
    ) where
        F: Future<Output = Result<Answer, String>> + Send + 'static,
    {
        let _click = self.chat_actions.click();
        self.change_paid(id, |shown, now| {
            shown.waiting += 1;
            now
        });
        // The number told by the server that these Stars were added to.
        let added_to = Arc::new(AtomicU64::new(u64::MAX));
        let added = Arc::clone(&added_to);
        let change = Change::new(
            Lane::Chat(id.peer),
            ChatAction::PaidReaction,
            move |live| {
                live.change_paid(id, |shown, now| {
                    if added_to.swap(shown.told, Ordering::AcqRel) == shown.told {
                        now
                    } else {
                        now.saturating_add(stars)
                    }
                });
            },
            move |live| {
                live.change_paid(id, |shown, now| {
                    shown.waiting -= 1;
                    if added.load(Ordering::Acquire) == shown.told {
                        now.saturating_sub(stars)
                    } else {
                        now
                    }
                });
                refund(live);
            },
            ask,
        );
        self.act(change.of_message(id).then(move |live, _| {
            live.change_paid(id, |shown, now| {
                shown.waiting -= 1;
                shown.own = true;
                now
            });
        }));
    }

    /// Changes the number of Stars on a message; `change` gets the number on screen.
    fn change_paid(&self, id: DataFullMsgId, change: impl FnOnce(&mut PaidShown, i32) -> i32) {
        let mut all = self
            .chat_actions
            .paid
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let shown = all.entry(id).or_default();
        let (now, own) = self.read_session(|s| paid_count(s, id));
        if now != shown.count {
            shown.told += 1;
            shown.own = own;
        }
        shown.count = change(shown, now).max(0);
        let (count, waiting) = (shown.count, shown.waiting > 0);
        let own = shown.own || waiting;
        self.show_in_message(id, |s| set_paid_count(s, id, count, own));
        if !waiting {
            all.remove(&id);
        }
    }

    /// `messages.updatePinnedMessage`.
    pub(crate) fn pin_or_unpin(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        pinned: bool,
    ) -> Result<(), String> {
        let id = full_id(peer_id, msg_id);
        let Some(peer) = self.input_peer(peer_id) else {
            return Err("Peer not found.".to_owned());
        };
        let _click = self.chat_actions.click();
        // The list of pinned messages can show one that is not loaded as a message of the chat.
        let before = self
            .read_session(|s| s.message(id).map(tg_data::Message::is_pinned))
            .unwrap_or(!pinned);
        let request = tl_fns::messages::UpdatePinnedMessage {
            silent: false,
            unpin: !pinned,
            pm_oneside: false,
            peer,
            id: msg_id.0,
        };
        let show = move |live: &Self, pinned: bool| {
            live.show_in_message(id, |s| {
                s.set_message_pinned(id, pinned);
            });
            crate::search_and_info::show_pinned(live, peer_id, msg_id, pinned);
        };
        let action = if pinned {
            ChatAction::Pin
        } else {
            ChatAction::Unpin
        };
        let change = Change::new(
            Lane::Chat(id.peer),
            action,
            move |live| show(live, pinned),
            move |live| {
                let now = live.read_session(|s| s.message(id).map(tg_data::Message::is_pinned));
                if now.is_none_or(|now| now == pinned) {
                    show(live, before);
                }
            },
            move |live| ask_updates(live, request),
        );
        self.act(change.of(Thing::Pinned(id)));
        Ok(())
    }

    /// `messages.unpinAllMessages` for the chat, one of its topics or one person of it.
    pub(crate) fn unpin_all(
        &self,
        peer_id: PeerId,
        topic_root_id: Option<MsgId>,
        saved_peer_id: Option<PeerId>,
    ) -> Result<(), String> {
        let data_peer = to_data_peer(peer_id);
        let Some(peer) = self.input_peer(peer_id) else {
            return Err("Peer not found.".to_owned());
        };
        let saved_peer_id = saved_peer_id.and_then(|peer| self.input_peer(peer));
        let topic = topic_root_id.map(to_data_msg);
        let _click = self.chat_actions.click();
        let pinned: Arc<Vec<DataFullMsgId>> = Arc::new(self.read_session(|s| {
            let in_topic = |m: &tg_data::Message| {
                topic.is_none_or(|topic| {
                    let top = m.reply_to.as_ref().and_then(|r| r.top_msg_id);
                    m.id == topic || top == Some(topic)
                })
            };
            stored_messages_ordered(s, data_peer)
                .into_iter()
                .filter(|m| m.flags.contains(MessageFlags::PINNED) && in_topic(m))
                .map(|m| m.full_id())
                .collect()
        }));
        let show = move |live: &Self, ids: &[DataFullMsgId], pinned: bool| {
            live.write_session(|s| {
                for &id in ids {
                    s.set_message_pinned(id, pinned);
                }
            });
            for &id in ids {
                live.message_changed(id);
            }
        };
        let again = Arc::clone(&pinned);
        let request = tl_fns::messages::UnpinAllMessages {
            peer,
            top_msg_id: topic_root_id.map(|id| id.0),
            saved_peer_id,
        };
        let change = Change::new(
            Lane::Chat(data_peer),
            ChatAction::UnpinAll,
            move |live| show(live, &pinned, false),
            move |live| show(live, &again, true),
            move |live| async move {
                let answer = live.ask_in_parts(data_peer, request, MOST_PARTS).await?;
                // Not all of them were known here.
                let reload = move || crate::search_and_info::reload_pinned(&live, peer_id);
                let _ = tokio::task::spawn_blocking(reload).await;
                Ok(answer)
            },
        );
        self.act(change.in_parts());
        Ok(())
    }

    /// Sends a request that does its work in parts again until the server has done all of it.
    pub(crate) async fn ask_in_parts<R>(
        &self,
        peer: tg_data::PeerId,
        request: R,
        most: usize,
    ) -> Result<Answer, String>
    where
        R: tg_tl::RemoteCall<Return = tl_enums::messages::AffectedHistory> + Send + Sync,
    {
        let rpc = self.runtime().rpc().clone();
        for _ in 0..most {
            let tl_enums::messages::AffectedHistory::AffectedHistory(part) =
                with_rpc_timeout(LIVE_RPC_TIMEOUT, rpc.invoke(&request)).await?;
            let applied =
                self.runtime()
                    .apply_affected_history(Some(peer), part.pts, part.pts_count);
            if let Err(error) = applied.await {
                tracing::debug!(%error, "messages.affectedHistory was not applied");
            }
            if part.offset <= 0 {
                break;
            }
        }
        Ok(Answer::Done)
    }

    /// Ticks tasks of a checklist, or takes the ticks away.
    pub(crate) fn tick_tasks(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        completed: &[i32],
        incompleted: &[i32],
    ) -> Result<Option<HistoryMessage>, String> {
        let id = full_id(peer_id, msg_id);
        let Some(peer) = self.input_peer(peer_id) else {
            return Err("Peer not found.".to_owned());
        };
        let _click = self.chat_actions.click();
        let mut tasks = [completed, incompleted].concat();
        tasks.sort_unstable();
        tasks.dedup();
        let of_these = tasks.clone();
        let ticks = move |s: &Session| {
            let list = match s.message(id).and_then(|m| m.media()) {
                Some(MessageMedia::TodoList(list)) => &list.completions[..],
                _ => &[],
            };
            let known = list.iter().filter(|c| of_these.contains(&c.id)).cloned();
            known.collect::<Vec<_>>()
        };
        let (own_peer, before) = self.read_session(|s| (s.self_peer_id(), ticks(s)));
        // Who ticked a task first stays.
        let mut after = before.clone();
        after.retain(|c| !incompleted.contains(&c.id));
        for &task in completed {
            if !after.iter().any(|c| c.id == task) {
                after.push(TodoCompletionData {
                    id: task,
                    completed_by: own_peer,
                    date: now_unix_i32(),
                });
            }
        }
        let request = tl_fns::messages::ToggleTodoCompleted {
            peer,
            msg_id: msg_id.0,
            completed: completed.to_vec(),
            incompleted: incompleted.to_vec(),
        };
        let ids = tasks.clone();
        let show = move |live: &Self, ticks: &[TodoCompletionData]| {
            live.show_in_message(id, |s| {
                change_checklist(s, id, |list| {
                    list.completions.retain(|c| !ids.contains(&c.id));
                    list.completions.extend_from_slice(ticks);
                });
            });
        };
        let undo = show.clone();
        let shown = after.clone();
        let change = Change::new(
            Lane::Chat(id.peer),
            ChatAction::Tick,
            move |live| show(live, &after),
            move |live| {
                if live.read_session(&ticks) == shown {
                    undo(live, &before);
                }
            },
            move |live| ask_updates(live, request),
        );
        self.act(change.of(Thing::Tasks(id, tasks)));
        Ok(self.shown_message(id))
    }

    /// Adds tasks to a checklist.
    pub(crate) fn add_tasks(
        &self,
        peer_id: PeerId,
        msg_id: MsgId,
        items: &[TodoItemInput],
        list: Vec<tl_enums::TodoItem>,
    ) -> Result<Option<HistoryMessage>, String> {
        let id = full_id(peer_id, msg_id);
        let Some(peer) = self.input_peer(peer_id) else {
            return Err("Peer not found.".to_owned());
        };
        let _click = self.chat_actions.click();
        let known: HashSet<i32> =
            self.read_session(|s| match s.message(id).and_then(|m| m.media()) {
                Some(MessageMedia::TodoList(list)) => list.items.iter().map(|i| i.id).collect(),
                _ => HashSet::new(),
            });
        let new: Vec<TodoItemData> = items
            .iter()
            .filter(|item| !known.contains(&item.id))
            .map(|item| TodoItemData {
                id: item.id,
                title: ui_text_to_data_text(&item.text),
            })
            .collect();
        let texts: Vec<_> = items.iter().map(|item| item.text.text.clone()).collect();
        let ids: Vec<i32> = new.iter().map(|item| item.id).collect();
        let request = tl_fns::messages::AppendTodoList {
            peer,
            msg_id: msg_id.0,
            list,
        };
        let change = Change::new(
            Lane::Chat(id.peer),
            ChatAction::AddTasks(texts),
            move |live| {
                live.show_in_message(id, |s| {
                    change_checklist(s, id, |list| {
                        for item in &new {
                            if !list.items.iter().any(|i| i.id == item.id) {
                                list.items.push(item.clone());
                            }
                        }
                    });
                });
            },
            move |live| {
                live.show_in_message(id, |s| {
                    change_checklist(s, id, |list| list.items.retain(|i| !ids.contains(&i.id)));
                });
            },
            move |live| ask_updates(live, request),
        );
        self.act(change.of_message(id));
        Ok(self.shown_message(id))
    }

    /// Changes the title and the tasks of a checklist; the ticks of the tasks that stay remain.
    pub(crate) fn edit_checklist(
        &self,
        id: DataFullMsgId,
        new: TodoListData,
        request: tl_fns::messages::EditMessage,
    ) -> Option<HistoryMessage> {
        let _click = self.chat_actions.click();
        let before = self.read_session(|s| match s.message(id)?.media()? {
            MessageMedia::TodoList(list) => Some(list.clone()),
            _ => None,
        })?;
        let shown = new.clone();
        let show = move |live: &Self, new: &TodoListData| {
            live.show_in_message(id, |s| {
                change_checklist(s, id, |list| {
                    let ticks = std::mem::take(&mut list.completions);
                    list.clone_from(new);
                    list.completions = ticks;
                });
            });
        };
        let change = Change::new(
            Lane::Chat(id.peer),
            ChatAction::EditChecklist,
            move |live| show(live, &new),
            move |live| {
                let same = |s: &Session| match s.message(id).and_then(|m| m.media()) {
                    Some(MessageMedia::TodoList(now)) => {
                        now.title == shown.title && now.items == shown.items
                    }
                    _ => false,
                };
                if live.read_session(same) {
                    show(live, &before);
                }
            },
            move |live| ask_edit(live, request),
        );
        self.act(change.of(Thing::Checklist(id)));
        self.shown_message(id)
    }
}

/// An edit that ends with its time limit. It does not enter the lane of the runtime: behind a slow
/// send it would still go out after the person was told that it did not.
async fn ask_edit(
    live: LiveSession,
    request: tl_fns::messages::EditMessage,
) -> Result<Answer, String> {
    match ask_updates(live, request).await {
        // An earlier try reached the server.
        Err(error) if error.contains("MESSAGE_NOT_MODIFIED") => Ok(Answer::Done),
        answer => answer,
    }
}
