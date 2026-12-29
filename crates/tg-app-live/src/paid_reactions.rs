//! Stars under posts (`Data::Reactions::schedulePaid`, `sendPaid`, `MessageReactions::_paid`).
//!
//! A click counts on the post and on the shown balance at once. When the time to undo it is over,
//! all clicks on the post are one payment ([`crate::money`]). One payment runs at a time.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tg_app_core::chat_helpers::backend::PaidReactionPrivacy;
use tg_app_core::history::paid_reactions::{
    PaidBoxInfo, PaidClick, PaidNote, PaidQueue, PaidReactionsBackend, PaidSender, Post,
    WaitingStars,
};
use tg_app_core::history::pending_sends::{BackgroundFailure, ChatAction};
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_core::user_error::{payment_unknown_text, stars_not_sent_text};
use tg_data::{FullMsgId, Message, PeerId as DataPeerId, Session};
use tg_storage::DraftKey as StoredKey;
use tg_storage::account::StoredDraft;
use tg_tl::{enums as tl_enums, functions as tl_fns};
use tokio::sync::Notify;
use tracing::debug;

use crate::convert::{from_data_peer, to_data_msg, to_data_peer};
use crate::kept_sends::UnsentNote;
use crate::money::{ASK_WITHIN, Paid, Trace, ask, own_stars_on, pay_order_once};
use crate::payments::{
    PushedBalances, ask_own_stars, load_own_stars, lock_stars, next_random_id, pushed_balances,
    shown_stars, stars_are_paid,
};
use crate::session::LiveSession;
use crate::stickers_reactions_extras::paid_reaction_privacy_to_tl;

/// The channels one can react as are asked for again after this time.
const WAYS_ARE_FRESH: Duration = Duration::from_secs(300);
/// The balance in an open box.
const BALANCE_IS_FRESH: Duration = Duration::from_secs(60);
/// So many new numbers are tried when the server calls them old.
const NEW_NUMBERS: usize = 3;
/// Why the balance did not come is told to a click that waits, not to one of much later.
const NO_BALANCE_IS_FRESH: Duration = Duration::from_secs(5);

/// The name a person chose for a post, until the server has taken it.
#[derive(Debug, Clone, Copy)]
struct Choice {
    shown: PaidReactionPrivacy,
    /// It was chosen for Stars, not only for those that are on the post already.
    with_stars: bool,
}

/// [`Choice`] in the file of the account.
#[derive(serde::Serialize, serde::Deserialize)]
struct KeptChoice {
    peer: i64,
    msg: i32,
    shown: KeptName,
    with_stars: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
enum KeptName {
    Own,
    Anonymous,
    Peer(i64),
}

impl From<PaidReactionPrivacy> for KeptName {
    fn from(shown: PaidReactionPrivacy) -> Self {
        match shown {
            PaidReactionPrivacy::Default => Self::Own,
            PaidReactionPrivacy::Anonymous => Self::Anonymous,
            PaidReactionPrivacy::Peer(peer) => Self::Peer(peer.0),
        }
    }
}

impl From<KeptName> for PaidReactionPrivacy {
    fn from(kept: KeptName) -> Self {
        match kept {
            KeptName::Own => Self::Default,
            KeptName::Anonymous => Self::Anonymous,
            KeptName::Peer(peer) => Self::Peer(PeerId(peer)),
        }
    }
}

/// How far the program is with closing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Closing {
    #[default]
    No,
    /// What waits is sent.
    Hurries,
    /// No payment begins any more.
    Closed,
}

#[derive(Default)]
struct State {
    queue: PaidQueue,
    /// The payment without an answer.
    sending: Option<WaitingStars>,
    /// The request of `sending` has gone out.
    is_sent: bool,
    /// One source for the note, the box, the list of reactions and the request.
    choices: HashMap<Post, Choice>,
    closing: Closing,
    /// Stars that were not taken while the program closes, and whether they may have been.
    lost: Vec<(WaitingStars, bool)>,
    /// The task that sends is alive.
    is_running: bool,
    is_asking_balance: bool,
    /// Why the balance did not come, for the click that asked.
    no_balance: Option<(Instant, String)>,
}

/// The Stars of one session that are not settled.
#[derive(Clone, Default)]
pub(crate) struct PaidReactions {
    state: Arc<Mutex<State>>,
    /// The times of the queue have changed.
    hurry: Arc<Notify>,
}

impl PaidReactions {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Brings back the choices the last run could not tell the server; one made since then wins.
    /// Returns whether there were some.
    pub(crate) fn restore_names(&self, text: &str) -> bool {
        let Ok(kept) = serde_json::from_str::<Vec<KeptChoice>>(text) else {
            return false;
        };
        let is_some = !kept.is_empty();
        let mut state = self.lock();
        let any_new = state.choices.values().any(|choice| choice.with_stars);
        for choice in kept {
            let post = (PeerId(choice.peer), MsgId(choice.msg));
            state.choices.entry(post).or_insert_with(|| Choice {
                shown: choice.shown.into(),
                with_stars: choice.with_stars && !any_new,
            });
        }
        is_some
    }

    #[cfg(test)]
    pub(crate) fn set_delay(&self, delay: Duration) {
        self.lock().queue = PaidQueue::with_delay(delay);
    }

    #[cfg(test)]
    pub(crate) fn is_idle(&self) -> bool {
        !self.lock().is_running
    }
}

fn full_id((peer, msg): Post) -> FullMsgId {
    FullMsgId::new(to_data_peer(peer), to_data_msg(msg))
}

/// The channel that gets the Stars of a message: a post, or its copy in the discussion group
/// (`HistoryItem::discussionPostOriginalSender`). `None`: the message takes none.
fn channel_of(session: &Session, message: &Message) -> Option<DataPeerId> {
    let chat = session.peer(message.peer_id)?;
    if chat.is_broadcast() {
        return Some(message.peer_id);
    }
    let from = message.forward_from.as_ref()?.saved_from_peer?;
    (chat.is_megagroup() && from.is_channel()).then_some(from)
}

/// What a request that ended well did.
enum Settled {
    /// The answer, not applied yet.
    Paid(Box<tl_enums::Updates>),
    /// The Stars arrived, but the answer did not.
    PaidBefore,
    /// It cost nothing.
    Free,
}

/// `RANDOM_ID_EXPIRED`: the server has not taken the payment.
fn is_old_number(error: &str) -> bool {
    error.contains("RANDOM_ID_EXPIRED")
}

impl LiveSession {
    /// Remembers whom the person chose for `post`: also when the Stars are not sent after all, so
    /// that the next click does not show somebody who wanted to be hidden.
    pub(crate) fn choose_paid_name(&self, post: Post, shown: PaidReactionPrivacy) {
        self.choose(post, shown, false);
        // The caller sends the name itself; Stars that wait go with it.
        let mut state = self.paid_reactions.lock();
        state.queue.renamed_elsewhere(post, shown);
    }

    fn choose(&self, post: Post, shown: PaidReactionPrivacy, with_stars: bool) {
        let own = self.paid_names_peer();
        let mut state = self.paid_reactions.lock();
        if with_stars {
            // Only the last choice for Stars says how the next ones on another post are seen.
            for other in state.choices.values_mut() {
                other.with_stars = false;
            }
        }
        state.choices.insert(post, Choice { shown, with_stars });
        self.keep_paid_names(own, &state);
    }

    /// The session is never locked after the state here: the reader of the drafts file does it the
    /// other way round.
    fn paid_names_peer(&self) -> DataPeerId {
        self.read_session(Session::self_peer_id)
    }

    /// Notes for the next start what the server has not taken yet: Stars of an account that wanted
    /// to be hidden would have its name then. Called with the lock, so that the last state wins.
    fn keep_paid_names(&self, own: DataPeerId, state: &State) {
        let kept = state
            .choices
            .iter()
            .map(|((peer, msg), choice)| KeptChoice {
                peer: peer.0,
                msg: msg.0,
                shown: choice.shown.into(),
                with_stars: choice.with_stars,
            });
        let kept: Vec<KeptChoice> = kept.collect();
        let text = serde_json::to_string(&kept).unwrap_or_default();
        let stored = (!kept.is_empty()).then(|| StoredDraft {
            text,
            ..StoredDraft::default()
        });
        self.local_drafts
            .set_stored(own, StoredKey::paid_names(), stored);
    }

    /// While Stars for `post` are on their way under the old name, the new one follows them: it
    /// would be overwritten otherwise. Returns whether that is so.
    pub(crate) fn rename_after_payment(&self, post: Post, shown: PaidReactionPrivacy) -> bool {
        let is_sending = {
            let state = self.paid_reactions.lock();
            state.sending.as_ref().is_some_and(|s| s.post == post)
        };
        is_sending && self.add_stars(post, 0, Some(shown)) == PaidClick::Added
    }

    /// The server has taken `shown` for the own Stars on `post`.
    pub(crate) fn paid_name_taken(&self, post: Post, shown: PaidReactionPrivacy) {
        {
            let own = self.paid_names_peer();
            let mut state = self.paid_reactions.lock();
            if state.choices.get(&post).is_some_and(|c| c.shown == shown) {
                state.choices.remove(&post);
                self.keep_paid_names(own, &state);
            }
        }
        self.set_message_paid_reaction_privacy(post, Some(shown));
        self.write_session(|s| {
            let peer = peer_of(s, shown);
            let message = s.message_mut(full_id(post));
            let reactions = message.and_then(|m| m.reactions.as_mut());
            let mut top = reactions.into_iter().flat_map(|r| &mut r.top_paid);
            if let Some(mine) = top.find(|entry| entry.my) {
                mine.peer = peer;
            }
        });
    }

    fn add_stars(&self, post: Post, stars: i32, shown: Option<PaidReactionPrivacy>) -> PaidClick {
        if let Some(shown) = shown {
            self.choose(post, shown, stars > 0);
        }
        self.ask_paid_reaction_privacy();
        let id = full_id(post);
        let channel = self.read_session(|s| {
            let channel = channel_of(s, s.message(id)?)?;
            Some(
                s.peer(channel)
                    .map_or(String::new(), |p| p.name().to_owned()),
            )
        });
        let Some(channel) = channel else {
            return PaidClick::Refused("The message takes no Stars.".to_owned());
        };
        let stars = stars.max(0);
        if stars > 0 {
            let Some(balance) = shown_stars(self) else {
                return self.ask_balance();
            };
            let missing = i64::from(stars) - balance;
            if missing > 0 {
                return PaidClick::TooFew { missing, channel };
            }
        } else if shown.is_none() {
            return PaidClick::Added;
        }
        let _click = self.chat_actions.click();
        lock_stars(self, i64::from(stars));
        let start = {
            let mut state = self.paid_reactions.lock();
            state.queue.add(post, stars, shown, Instant::now());
            !std::mem::replace(&mut state.is_running, true)
        };
        self.show_local_stars(id, stars);
        if start {
            let live = self.clone();
            self.runtime().tokio_handle().spawn(live.send_when_due());
        }
        PaidClick::Added
    }

    /// `MaybeRequestBalanceIncrease` waits for the balance before it compares.
    fn ask_balance(&self) -> PaidClick {
        let mut state = self.paid_reactions.lock();
        let refused = state.no_balance.take();
        if let Some((_, error)) = refused.filter(|(at, _)| at.elapsed() < NO_BALANCE_IS_FRESH) {
            return PaidClick::Refused(error);
        }
        if std::mem::replace(&mut state.is_asking_balance, true) {
            return PaidClick::Asking;
        }
        drop(state);
        let live = self.clone();
        self.runtime().tokio_handle().spawn_blocking(move || {
            let answer = load_own_stars(&live);
            let mut state = live.paid_reactions.lock();
            state.is_asking_balance = false;
            state.no_balance = answer.err().map(|error| (Instant::now(), error));
            drop(state);
            live.bridge_state().notify_ui();
        });
        PaidClick::Asking
    }

    /// Shows `stars` more on the post, or less.
    fn show_local_stars(&self, id: FullMsgId, stars: i32) {
        self.write_session(|s| s.add_local_stars(id, stars));
        self.message_changed(id);
        self.bridge_state().mark_views_changed();
        self.bridge_state().notify_ui();
    }

    /// `Reactions::undoScheduledPaid`.
    fn undo_stars(&self, post: Post) {
        let _click = self.chat_actions.click();
        let undone = self.paid_reactions.lock().queue.undo(post);
        if undone > 0 {
            lock_stars(self, -i64::from(undone));
            self.show_local_stars(full_id(post), -undone);
        }
    }

    /// `Reactions::sendPaid`: sends what is due, one payment after another, until nothing waits.
    async fn send_when_due(self) {
        loop {
            let (due, next) = {
                let mut state = self.paid_reactions.lock();
                let due = state.queue.take_due(Instant::now());
                state.sending.clone_from(&due);
                state.is_sent = false;
                let next = state.queue.next_due();
                if due.is_none() && next.is_none() {
                    state.is_running = false;
                    return;
                }
                (due, next)
            };
            if let Some(due) = due {
                let live = self.clone();
                // Whatever became of it: a payment that has an end in the file is not sent again.
                let _ = tokio::task::spawn_blocking(move || live.send_stars(&due)).await;
                self.paid_reactions.lock().sending = None;
            } else if let Some(next) = next {
                tokio::select! {
                    () = tokio::time::sleep_until(next.into()) => {}
                    () = self.paid_reactions.hurry.notified() => {}
                }
            }
        }
    }

    fn send_stars(&self, due: &WaitingStars) {
        let id = full_id(due.post);
        // One that is not loaded any more may still be there: the server refuses a deleted one.
        let gone = || self.read_session(|s| s.message(id).is_none());
        // What the note says too.
        let shown = self.shown_as(due.post);
        let sent = Cell::new(None);
        let answer = if due.stars == 0 {
            self.send_paid_name(due, shown)
        } else {
            self.pay_stars(due, shown, &sent)
        };
        // Without an answer they stay off the balance, until the server tells it. When an older
        // payment is not clear yet, nothing was sent for this one.
        let maybe_paid = match &answer {
            Ok(settled) => !matches!(settled, Settled::Free),
            Err(error) => *error == payment_unknown_text(),
        };
        match sent.get().filter(|_| maybe_paid) {
            Some(before) => stars_are_paid(self, i64::from(due.stars), before),
            None => lock_stars(self, -i64::from(due.stars)),
        }
        self.write_session(|s| s.add_local_stars(id, -due.stars));
        if answer.is_ok() {
            if due.stars > 0 {
                let told = match &answer {
                    Ok(Settled::Paid(updates)) => Some(&**updates),
                    _ => None,
                };
                self.paid_reactions_sent_as(shown, told);
            }
            if let Some(shown) = shown {
                self.paid_name_taken(due.post, shown);
            }
        }
        {
            let mut state = self.paid_reactions.lock();
            // It has its end: the program does not tell of it twice.
            state.sending = None;
            if answer.is_err() && due.stars > 0 && state.closing == Closing::Hurries {
                let maybe = maybe_paid && sent.get().is_some();
                state.lost.push((due.clone(), maybe));
            }
        }
        match answer {
            Ok(Settled::Paid(updates)) => {
                self.apply_updates_to_session(&updates);
            }
            Ok(Settled::PaidBefore) => {
                let (peer, msg) = due.post;
                if let Err(error) = self.refresh_messages_reactions_live(peer, &[msg]) {
                    debug!(%error, "the reactions of a paid post did not load");
                }
            }
            Ok(Settled::Free) => {}
            Err(error) if gone() => debug!(%error, "Stars for a message that is gone"),
            Err(error) => {
                let action = match due.stars {
                    0 => ChatAction::PaidPrivacy,
                    _ => ChatAction::PaidReaction,
                };
                let failure = BackgroundFailure::Action { action, error };
                self.background_failures.add(failure);
            }
        }
        self.show_local_stars(id, 0);
        if due.stars > 0 {
            let live = self.clone();
            self.runtime().tokio_handle().spawn(ask_own_stars(live));
        }
    }

    /// `Reactions::sendPaidRequest`. `sent` is set when the request goes out.
    fn pay_stars(
        &self,
        due: &WaitingStars,
        shown: Option<PaidReactionPrivacy>,
        sent: &Cell<Option<PushedBalances>>,
    ) -> Result<Settled, String> {
        let (peer, msg) = due.post;
        let input = self.input_peer(peer).ok_or_else(stars_not_sent_text)?;
        let private = shown.map(|shown| paid_reaction_privacy_to_tl(self, shown));
        let private = private.transpose()?;
        // Another click on the same post is another order: an old payment that went through after
        // all is never taken for the new one.
        let order = next_random_id(self).to_string();
        let wanted = Cell::new(0);
        let prepare = || {
            let before =
                own_stars_on(self, peer, msg).map_err(
                    |error| match tg_api::RpcError::find_in_text(&error) {
                        Some(_) => error,
                        None => stars_not_sent_text(),
                    },
                )?;
            let known = || {
                self.read_session(|s| {
                    let message = s.message(full_id(due.post));
                    let reactions = message.and_then(|m| m.reactions.as_ref());
                    reactions.map_or(0, tg_data::MessageReactionsSummary::my_stars)
                })
            };
            wanted.set(before.unwrap_or_else(known).saturating_add(due.stars));
            // The last moment to stop: the program tells at its next start what was not sent.
            {
                let mut state = self.paid_reactions.lock();
                if state.closing == Closing::Closed {
                    return Err(stars_not_sent_text());
                }
                state.is_sent = true;
            }
            sent.set(Some(pushed_balances(self)));
            Ok(Trace::Reaction {
                peer: peer.0,
                msg: msg.0,
                stars: wanted.get(),
            })
        };
        let send = |limit| {
            let mut answer = Err(String::new());
            // The number stays the same while the connection repeats the request. One the server
            // calls old may be old because the request was repeated for long: a new one is used only
            // when the Stars are not on the post.
            for number in 0..NEW_NUMBERS {
                if number > 0 {
                    match own_stars_on(self, peer, msg) {
                        Ok(Some(now)) if now >= wanted.get() => return Ok(None),
                        Ok(Some(_)) => {}
                        // No refusal: nobody knows now whether they were paid.
                        _ => return Err("Whether the Stars arrived is not known.".to_owned()),
                    }
                }
                let request = tl_fns::messages::SendPaidReaction {
                    peer: input.clone(),
                    msg_id: msg.0,
                    count: due.stars,
                    random_id: next_random_id(self),
                    private: private.clone(),
                };
                answer = ask(self, request, limit);
                if !answer.as_ref().is_err_and(|error| is_old_number(error)) {
                    break;
                }
            }
            answer.map(Some)
        };
        let what = format!("reaction:{}:{}", peer.0, msg.0);
        Ok(match pay_order_once(self, &what, &order, prepare, send)? {
            Paid::Now(Some(updates)) => Settled::Paid(Box::new(updates)),
            Paid::Now(None) | Paid::Before => Settled::PaidBefore,
        })
    }

    /// `Reactions::sendPaidPrivacyRequest`.
    fn send_paid_name(
        &self,
        due: &WaitingStars,
        shown: Option<PaidReactionPrivacy>,
    ) -> Result<Settled, String> {
        let shown = shown.ok_or_else(|| "Nobody was chosen.".to_owned())?;
        let peer = self.input_peer(due.post.0);
        let peer = peer.ok_or_else(|| "The chat is not known.".to_owned())?;
        let request = tl_fns::messages::TogglePaidReactionPrivacy {
            peer,
            msg_id: due.post.1.0,
            r#private: paid_reaction_privacy_to_tl(self, shown)?,
        };
        if !ask(self, request, ASK_WITHIN)? {
            return Err("The server did not change it.".to_owned());
        }
        Ok(Settled::Free)
    }

    /// Sends what waits, as the program closes (`Reactions::isQuitPrevent`).
    pub(crate) fn hurry_paid_reactions(&self) {
        let mut state = self.paid_reactions.lock();
        state.closing = Closing::Hurries;
        state.queue.hurry(Instant::now());
        drop(state);
        self.paid_reactions.hurry.notify_one();
    }

    /// Gives [`Self::hurry_paid_reactions`] until `limit`. Then no payment begins any more: what was
    /// not sent, or has no answer, is told at the next start and never paid by itself.
    pub(crate) fn finish_paid_reactions(&self, limit: Duration, note: &mut UnsentNote) {
        let deadline = Instant::now() + limit;
        while self.paid_reactions.lock().is_running && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        let lost = {
            let mut state = self.paid_reactions.lock();
            state.closing = Closing::Closed;
            let mut lost = std::mem::take(&mut state.lost);
            let is_sent = state.is_sent;
            lost.extend(state.sending.clone().map(|sending| (sending, is_sent)));
            let waiting = state.queue.take_all().into_iter();
            lost.extend(waiting.map(|waiting| (waiting, false)));
            lost
        };
        for (stars, maybe_sent) in lost.into_iter().filter(|(lost, _)| lost.stars > 0) {
            let channel = self.read_session(|s| {
                let of_post = s
                    .message(full_id(stars.post))
                    .and_then(|m| channel_of(s, m));
                let channel = of_post.unwrap_or_else(|| to_data_peer(stars.post.0));
                s.peer(channel)
                    .map_or(String::new(), |p| p.name().to_owned())
            });
            let count = tg_lang::tr::lng_prize_credits_amount(i64::from(stars.stars));
            note.add(format!("{channel}: {count}"), maybe_sent);
        }
    }

    /// As whom the Stars of a post are seen (`MessageReactions::localPaidShownPeer`), the last
    /// choice of the person first. `None`: nobody knows, and the server decides.
    fn shown_as(&self, post: Post) -> Option<PaidReactionPrivacy> {
        let (chosen, hides) = {
            let state = self.paid_reactions.lock();
            let chosen = state.choices.get(&post).map(|c| c.shown);
            let waiting = || state.queue.get(post).and_then(|w| w.shown);
            let sending = || {
                let sending = state.sending.as_ref().filter(|s| s.post == post);
                sending.and_then(|s| s.shown)
            };
            let hides = state
                .choices
                .values()
                .any(|c| c.with_stars && c.shown == PaidReactionPrivacy::Anonymous);
            (chosen.or_else(waiting).or_else(sending), hides)
        };
        let of_post = || {
            self.read_session(|s| {
                let reactions = s.message(full_id(post))?.reactions.as_ref()?;
                let mine = reactions.top_paid.iter().find(|entry| entry.my)?;
                Some(privacy_of(s, mine.peer))
            })
        };
        chosen
            .or_else(of_post)
            .or_else(|| self.cached_message_paid_reaction_privacy(post.0, post.1))
            // With the Stars that failed the account would be hidden now.
            .or(hides.then_some(PaidReactionPrivacy::Anonymous))
            .or_else(|| self.known_paid_reaction_privacy())
    }

    /// The channels of this account that can be the sender of Stars in `channel`
    /// (`Main::SendAsType::PaidReaction`).
    fn channels_to_react_as(&self, channel: DataPeerId) -> Vec<DataPeerId> {
        let Some(peer) = self.input_peer(from_data_peer(channel)) else {
            return Vec::new();
        };
        let known = self.read_shown(
            format!("react with Stars as {}", channel.0),
            WAYS_ARE_FRESH,
            move |live| {
                let request = tl_fns::channels::GetSendAs {
                    for_paid_reactions: true,
                    for_live_stories: false,
                    peer,
                };
                let tl_enums::channels::SendAsPeers::SendAsPeers(answer) =
                    ask(live, request, ASK_WITHIN)?;
                live.write_session(|s| {
                    tg_api::convert::apply_tl_users_and_chats(s, &answer.users, &answer.chats);
                });
                let peers = answer.peers.iter();
                let peers = peers.map(|tl_enums::SendAsPeer::SendAsPeer(entry)| {
                    tg_api::convert::peer_id_from_tl(&entry.peer)
                });
                Ok(peers.collect::<Vec<_>>())
            },
        );
        known.unwrap_or_default()
    }

    fn stars_box(&self, post: Post) -> Option<PaidBoxInfo> {
        let id = full_id(post);
        let channel = self.read_session(|s| channel_of(s, s.message(id)?))?;
        self.read_shown("own Stars".to_owned(), BALANCE_IS_FRESH, load_own_stars);
        self.ask_paid_reaction_privacy();
        let known = self.shown_as(post);
        let shown = known.unwrap_or_default();
        let channels = self.channels_to_react_as(channel);
        let (name, senders) = self.read_session(|s| {
            let sender = |peer: Option<DataPeerId>, stars, my: bool| {
                let known = peer.and_then(|peer| s.peer(peer));
                PaidSender {
                    peer: peer.map(from_data_peer),
                    name: known.map_or(String::new(), |p| p.short_name().to_owned()),
                    stars,
                    mine: my.then(|| privacy_of(s, peer)),
                }
            };
            // `HistoryItem::topPaidReactionsWithLocal`.
            let reactions = s.message(id).and_then(|m| m.reactions.as_ref());
            let top = reactions.map(|r| &r.top_paid[..]).unwrap_or_default();
            let local = s.local_stars(id);
            let mut known: Vec<PaidSender> = Vec::new();
            for entry in top.iter().filter(|entry| !entry.my) {
                known.push(sender(entry.peer, entry.count, false));
            }
            let mine = reactions.map_or(0, tg_data::MessageReactionsSummary::my_stars) + local;
            if mine > 0 {
                known.push(sender(peer_of(s, shown), mine, true));
            }
            let own = Some(s.self_peer_id());
            let ways = [peer_of(s, shown), own, None].into_iter();
            let ways = ways.chain(channels.into_iter().map(Some));
            let ways = ways.map(|peer| sender(peer, 0, true)).collect();
            let name = s
                .peer(channel)
                .map_or(String::new(), |p| p.name().to_owned());
            (name, PaidBoxInfo::senders_of(known, ways))
        });
        let config = self.cache.lock().map(|cache| cache.paid_reactions);
        Some(PaidBoxInfo {
            channel: name,
            max: config.unwrap_or_default().max_per_reaction,
            balance: shown_stars(self),
            shown: known,
            senders,
        })
    }
}

/// Who is seen; `None` for nobody.
fn peer_of(session: &Session, shown: PaidReactionPrivacy) -> Option<DataPeerId> {
    match shown {
        PaidReactionPrivacy::Default => Some(session.self_peer_id()),
        PaidReactionPrivacy::Anonymous => None,
        PaidReactionPrivacy::Peer(peer) => Some(to_data_peer(peer)),
    }
}

/// The other way of [`peer_of`].
fn privacy_of(session: &Session, peer: Option<DataPeerId>) -> PaidReactionPrivacy {
    match peer {
        None => PaidReactionPrivacy::Anonymous,
        Some(peer) if peer == session.self_peer_id() => PaidReactionPrivacy::Default,
        Some(peer) => PaidReactionPrivacy::Peer(PeerId(peer.0)),
    }
}

impl PaidReactionsBackend for LiveSession {
    fn add_paid_reaction(
        &mut self,
        (peer, msg): Post,
        stars: i32,
        shown: Option<PaidReactionPrivacy>,
    ) -> PaidClick {
        self.add_stars(self.home(peer, msg), stars, shown)
    }

    fn undo_paid_reaction(&mut self, (peer, msg): Post) {
        self.undo_stars(self.home(peer, msg));
    }

    fn paid_note(&self) -> Option<PaidNote> {
        let (post, stars, left, total) = {
            let state = self.paid_reactions.lock();
            let (waiting, left) = state.queue.note(Instant::now())?;
            (waiting.post, waiting.stars, left, state.queue.delay())
        };
        Some(PaidNote {
            post,
            stars,
            anonymous: self.shown_as(post) == Some(PaidReactionPrivacy::Anonymous),
            left,
            total,
        })
    }

    fn paid_shown(&self, (peer, msg): Post) -> Option<PaidReactionPrivacy> {
        self.shown_as(self.home(peer, msg))
    }

    fn paid_box(&self, (peer, msg): Post) -> Option<PaidBoxInfo> {
        self.stars_box(self.home(peer, msg))
    }
}
