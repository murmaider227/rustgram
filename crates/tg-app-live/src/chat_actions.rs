//! Everyday actions that do not hold up the window: a vote, a reaction, a pin, a tick in a
//! checklist, archive, mute and so on.
//!
//! What was clicked shows at once. The request goes out in the background, in the lane of its
//! chat: one after another, in the order of the clicks. Two quick clicks on the same thing end in
//! the state of the last one; what was not sent yet is replaced, so nothing goes out twice. A
//! refusal, or no answer in time, takes the change back and is reported as a
//! [`BackgroundFailure::Action`].
//!
//! The lanes are apart from the send / edit / delete lane of the runtime: a vote nobody answers must
//! not hold up the texts of all chats. The updates of an answer still go through the one
//! `UpdatesHandler` of the runtime ([`LiveSession::apply_updates_to_session`]).

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tg_api::RpcClient;
use tg_data::{FullMsgId as DataFullMsgId, PeerId as DataPeerId};
use tg_tl::enums as tl_enums;

use tg_app_core::core_types::dto::engagement::{UnreadThingsKind, UnreadThingsScope};
use tg_app_core::history::pending_sends::{BackgroundFailure, ChatAction};
use tg_app_core::stand_in::types::MsgId;

use crate::media::with_rpc_timeout;
use crate::session::{LIVE_RPC_TIMEOUT, LiveSession};

/// The time limit of a request that does its work in parts.
const PARTS_LIMIT: Duration = Duration::from_secs(120);

/// Requests of one lane go out one after another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Lane {
    /// Everything about one chat and its messages.
    Chat(DataPeerId),
    /// The order and the folders of the chat list.
    ChatList,
}

/// What a change is about. A later change of the same thing in the lane takes the place of one
/// that was not sent yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Thing {
    Reactions(DataFullMsgId),
    Vote(DataFullMsgId),
    PollClosed(DataFullMsgId),
    /// Who is seen as the sender of paid reactions.
    PaidPrivacy(DataFullMsgId),
    Pinned(DataFullMsgId),
    /// The title and the list of tasks.
    Checklist(DataFullMsgId),
    /// Tasks of a checklist.
    Tasks(DataFullMsgId, Vec<i32>),
    Muted(DataPeerId),
    TopicMuted(DataPeerId, MsgId),
    TopicSound(DataPeerId, MsgId),
    Sound(DataPeerId),
    Archived(DataPeerId),
    ChatPinned(DataPeerId),
    /// The order of the pinned chats, of the archive or of the main list.
    PinOrder(bool),
    /// The chats of a folder and their pins.
    Folder(i32),
    /// The order of the folders.
    FolderOrder,
    TopicPinned(DataPeerId, MsgId),
    TopicClosed(DataPeerId, MsgId),
    /// The translate bar of a chat.
    TranslationHidden(DataPeerId),
    /// The order of the pinned topics of a forum.
    TopicOrder(DataPeerId),
    UnreadMark(DataPeerId),
    /// The mentions, reactions or votes of a chat or a part of it, marked as read.
    ReadThings(UnreadThingsScope, UnreadThingsKind),
    /// A chat cleared or deleted.
    Removed(DataPeerId),
    Blocked(DataPeerId),
    Joined(DataPeerId),
}

impl Thing {
    /// The message it belongs to.
    pub(crate) const fn message(&self) -> Option<DataFullMsgId> {
        match self {
            Self::Reactions(id)
            | Self::Vote(id)
            | Self::PollClosed(id)
            | Self::PaidPrivacy(id)
            | Self::Pinned(id)
            | Self::Checklist(id)
            | Self::Tasks(id, _) => Some(*id),
            _ => None,
        }
    }
}

/// What the server answered.
#[derive(Debug)]
pub(crate) enum Answer {
    /// To be applied.
    Updates(tl_enums::Updates),
    /// The runtime applied them already; only the caches of the views are left.
    Applied(Option<tl_enums::Updates>),
    /// Nothing to apply.
    Done,
}

type Asked = Pin<Box<dyn Future<Output = Result<Answer, String>> + Send>>;
type Ask = Box<dyn FnOnce(LiveSession) -> Asked + Send>;
type Done = Box<dyn FnOnce(&LiveSession, &tl_enums::Updates) + Send>;
type Step = Arc<dyn Fn(&LiveSession) + Send + Sync>;

/// One change made with a click.
///
/// `undo` leaves a state alone that is not the one `show` made: another device or another person
/// changed it since, and the server told of it.
pub(crate) struct Change {
    lane: Lane,
    /// `None`: every click counts, such as Stars that were paid.
    thing: Option<Thing>,
    action: ChatAction,
    /// The message it is about: nobody needs to hear of a refusal when it is gone.
    message: Option<DataFullMsgId>,
    /// Puts the new state on screen. It may run again when an earlier answer came in between.
    show: Step,
    /// Puts back what the server has.
    undo: Step,
    /// Taken when it is sent.
    ask: Option<Ask>,
    done: Option<Done>,
    /// It stays when the server refuses, and nobody is told.
    stays: bool,
    /// A good answer shows it once more.
    shown_again: bool,
    /// Shown once more before the request, which sends what is on screen.
    sends_the_screen: bool,
    limit: Duration,
}

impl Change {
    pub(crate) fn new<F>(
        lane: Lane,
        action: ChatAction,
        show: impl Fn(&LiveSession) + Send + Sync + 'static,
        undo: impl Fn(&LiveSession) + Send + Sync + 'static,
        ask: impl FnOnce(LiveSession) -> F + Send + 'static,
    ) -> Self
    where
        F: Future<Output = Result<Answer, String>> + Send + 'static,
    {
        Self {
            lane,
            thing: None,
            action,
            message: None,
            show: Arc::new(show),
            undo: Arc::new(undo),
            ask: Some(Box::new(move |live| Box::pin(ask(live)))),
            done: None,
            stays: false,
            shown_again: false,
            sends_the_screen: false,
            limit: LIVE_RPC_TIMEOUT,
        }
    }

    /// A later change of `thing` replaces this one.
    pub(crate) fn of(mut self, thing: Thing) -> Self {
        self.message = thing.message();
        self.thing = Some(thing);
        self
    }

    pub(crate) fn of_message(mut self, id: DataFullMsgId) -> Self {
        self.message = Some(id);
        self
    }

    /// The request does its work in parts, each with a time limit of its own.
    pub(crate) fn in_parts(mut self) -> Self {
        self.limit = PARTS_LIMIT;
        self
    }

    /// It stays when the server refuses, as Telegram Desktop does it.
    pub(crate) fn stays(mut self, stays: bool) -> Self {
        self.stays = stays;
        self
    }

    /// Shown once more with a good answer: what it changed may have come back while the server was
    /// asked.
    pub(crate) fn shown_again(mut self) -> Self {
        self.shown_again = true;
        self
    }

    /// The request sends what is on screen: an update of another device may have taken the change
    /// away while it waited.
    pub(crate) fn sends_the_screen(mut self) -> Self {
        self.sends_the_screen = true;
        self
    }

    /// Runs after the updates of a good answer were applied.
    pub(crate) fn then(
        mut self,
        done: impl FnOnce(&LiveSession, &tl_enums::Updates) + Send + 'static,
    ) -> Self {
        self.done = Some(Box::new(done));
        self
    }
}

fn one_after_another(first: &Step, then: &Step) -> Step {
    let (first, then) = (Arc::clone(first), Arc::clone(then));
    Arc::new(move |live| {
        first(live);
        then(live);
    })
}

#[derive(Default)]
struct Waiting {
    /// The first change of each lane is the one the server was asked for.
    lanes: HashMap<Lane, VecDeque<Change>>,
}

/// Changes the server has not answered.
#[derive(Clone, Default)]
pub(crate) struct ChatActions {
    waiting: Arc<Mutex<Waiting>>,
    /// Held while a click reads what is on screen and changes it, and while an answer changes it:
    /// one of them does not work on what the other has half done.
    screen: Arc<Mutex<()>>,
    /// Stars on their way, by message.
    pub(crate) paid: Arc<Mutex<HashMap<DataFullMsgId, crate::message_actions::PaidShown>>>,
    /// Tests of a server that does not answer do not wait for the real time limit.
    #[cfg(test)]
    pub(crate) answer_within: Arc<std::sync::OnceLock<Duration>>,
}

impl ChatActions {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Taken by a click before it looks at the state it is about to change.
    pub(crate) fn click(&self) -> MutexGuard<'_, ()> {
        self.screen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(not(test))]
    fn limit(&self, change: &Change) -> Duration {
        change.limit
    }

    #[cfg(test)]
    fn limit(&self, change: &Change) -> Duration {
        self.answer_within.get().copied().unwrap_or(change.limit)
    }

    /// Whether the server has answered everything.
    pub(crate) fn is_idle(&self) -> bool {
        self.lock().lanes.is_empty()
    }

    /// Whether `thing` waits for the server.
    pub(crate) fn is_waiting(&self, lane: Lane, thing: &Thing) -> bool {
        self.lock()
            .lanes
            .get(&lane)
            .is_some_and(|queue| queue.iter().any(|c| c.thing.as_ref() == Some(thing)))
    }

    /// Puts `change` into its lane; `true` when nothing else was in it.
    fn push(&self, mut change: Change) -> bool {
        let mut waiting = self.lock();
        let queue = waiting.lanes.entry(change.lane).or_default();
        let replaced = queue
            .iter()
            .skip(1)
            .position(|c| c.thing.is_some() && c.thing == change.thing)
            .and_then(|at| queue.remove(at + 1));
        if let Some(replaced) = replaced {
            change.show = one_after_another(&replaced.show, &change.show);
            change.undo = one_after_another(&change.undo, &replaced.undo);
        }
        queue.push_back(change);
        queue.len() == 1
    }

    /// The request of the first change in the lane, how long it may take, and what is shown
    /// before it.
    fn begin(&self, lane: Lane) -> Option<(Ask, Duration, Option<Step>)> {
        let mut waiting = self.lock();
        let first = waiting.lanes.get_mut(&lane).and_then(VecDeque::front_mut);
        match first {
            Some(change) => {
                let show = change.sends_the_screen.then(|| Arc::clone(&change.show));
                let ask = change.ask.take()?;
                Some((ask, self.limit(change), show))
            }
            None => {
                waiting.lanes.remove(&lane);
                None
            }
        }
    }

    /// What the changes behind the first one of the lane show.
    fn behind(&self, lane: Lane) -> Vec<Step> {
        let waiting = self.lock();
        let queue = waiting.lanes.get(&lane).into_iter().flatten();
        queue.skip(1).map(|c| Arc::clone(&c.show)).collect()
    }

    /// Takes the first change out of the lane. When the server refused it, the next change of the
    /// same thing goes back to what this one would have gone back to. Also returns whether there is
    /// such a change, and what the rest of the lane shows.
    fn end(&self, lane: Lane, refused: bool) -> Option<(Change, bool, Vec<Step>)> {
        let mut waiting = self.lock();
        let queue = waiting.lanes.get_mut(&lane)?;
        let change = queue.pop_front()?;
        let next = queue
            .iter_mut()
            .find(|c| c.thing.is_some() && c.thing == change.thing);
        let changed_again = next.is_some();
        if let Some(next) = next
            && refused
        {
            next.undo = one_after_another(&next.undo, &change.undo);
        }
        let later = queue.iter().map(|c| Arc::clone(&c.show)).collect();
        Some((change, changed_again, later))
    }
}

impl LiveSession {
    /// Shows `change` and asks the server for it in the background. The caller holds
    /// [`ChatActions::click`] since it looked at the state before.
    pub(crate) fn act(&self, change: Change) {
        let lane = change.lane;
        let show = Arc::clone(&change.show);
        let first = self.chat_actions.push(change);
        show(self);
        self.bridge_state().mark_views_changed();
        self.bridge_state().notify_ui();
        if first {
            let live = self.clone();
            self.runtime().tokio_handle().spawn(live.run_lane(lane));
        }
    }

    async fn run_lane(self, lane: Lane) {
        while let Some((ask, limit, show)) = self.chat_actions.begin(lane) {
            if let Some(show) = show {
                let live = self.clone();
                let shown = tokio::task::spawn_blocking(move || {
                    let _screen = live.chat_actions.click();
                    show(&live);
                    // What was clicked meanwhile stays on screen.
                    for later in live.chat_actions.behind(lane) {
                        later(&live);
                    }
                });
                if shown.await.is_err() {
                    // The runtime is closing.
                    return;
                }
            }
            let answer = with_rpc_timeout(limit, ask(self.clone())).await;
            let live = self.clone();
            let settled = tokio::task::spawn_blocking(move || live.settle_change(lane, answer));
            if settled.await.is_err() {
                // The runtime is closing.
                return;
            }
        }
    }

    fn settle_change(&self, lane: Lane, answer: Result<Answer, String>) {
        let answered = answer.map(|answer| match answer {
            // Not under the lock of the screen: a gap in the updates is asked for here.
            Answer::Updates(updates) => {
                self.apply_updates_to_session(&updates);
                Some(updates)
            }
            Answer::Applied(updates) => {
                if let Some(updates) = &updates {
                    self.apply_updates_side_caches(updates);
                }
                updates
            }
            Answer::Done => None,
        });
        let _screen = self.chat_actions.click();
        let Some((change, changed_again, later)) = self.chat_actions.end(lane, answered.is_err())
        else {
            return;
        };
        match answered {
            Ok(updates) => {
                if change.shown_again {
                    (change.show)(self);
                }
                if let (Some(done), Some(updates)) = (change.done, updates) {
                    done(self, &updates);
                }
            }
            // The later change of the same thing has its own answer.
            Err(_) if changed_again => {}
            Err(error) if change.stays => {
                tracing::debug!(%error, action = ?change.action, "refused");
            }
            Err(error) => {
                (change.undo)(self);
                let gone = change
                    .message
                    .is_some_and(|id| self.read_session(|s| s.message(id).is_none()));
                if !gone && error != crate::removal_hold::TAKEN_BACK {
                    self.background_failures.add(BackgroundFailure::Action {
                        action: change.action,
                        error,
                    });
                }
            }
        }
        for show in later {
            show(self);
        }
        if let Some(id) = change.message {
            self.message_changed(id);
        }
        self.bridge_state().mark_views_changed();
        self.bridge_state().notify_ui();
    }

    /// The open history reads `id` again.
    pub(crate) fn message_changed(&self, id: DataFullMsgId) {
        let bridge = self.bridge_state();
        bridge.record_message_edited(id.peer, id.msg);
        bridge.notify_chat_changed(id.peer);
    }

    /// Waits until the server has answered every action. For tests and the end of the program.
    #[doc(hidden)]
    pub fn wait_chat_actions(&self, limit: Duration) -> bool {
        let deadline = std::time::Instant::now() + limit;
        while !self.chat_actions.is_idle() {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        true
    }
}

/// Sends `request`; its updates are applied when the answer is settled.
pub(crate) async fn ask_updates<R>(live: LiveSession, request: R) -> Result<Answer, String>
where
    R: tg_tl::RemoteCall<Return = tl_enums::Updates> + Send + Sync + 'static,
{
    let rpc = live.runtime().rpc().clone();
    let answer = rpc.invoke(&request).await;
    answer.map(Answer::Updates).map_err(|e| e.to_string())
}
