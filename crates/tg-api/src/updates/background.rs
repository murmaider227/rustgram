//! Requests of the updates path that run beside the caller's loop (TGB-3442).
//!
//! An [`UpdatesHandler`] made with [`UpdatesHandler::in_background`] never waits for the server:
//! `updates.getState`, `updates.getDifference`, `updates.getChannelDifference` and the reloads
//! that an update asks for are handed out by [`UpdatesHandler::next_request`], the caller sends
//! them where it likes and gives every answer back to [`UpdatesHandler::finish_request`].
//!
//! The rules (`api/api_updates.cpp`, `data/data_pts_waiter.cpp`):
//! - one request at a time per [`UpdatesLane`]: the account's difference, each channel's
//!   difference, each kind of reload. A second one asked for meanwhile repeats after the first;
//! - what arrives while the account's or the channel's difference is missing is kept in arrival
//!   order and applied after it ([`UpdatesHandler::replay_held`]). `pts` then drops what the
//!   difference already brought;
//! - an answer to a request that was replaced meanwhile (state restored, channel removed) is
//!   dropped, see [`UpdatesHandler::is_current`].
//!
//! Limits: [`MAX_HELD_UPDATES`] and [`MAX_HELD_CHANNEL_UPDATES`] for what is kept (beyond them
//! it is dropped and one more difference is asked for), one request per lane, and at most
//! [`MAX_CHANNEL_REQUESTS`] and [`MAX_RELOAD_REQUESTS`] of them on their way at once.

use std::collections::{HashMap, HashSet, VecDeque};

use tg_data::{
    ChannelId, ChannelUpdateEnvelope, MsgId, PeerId, PersistedUpdatesState, Session, UpdateAction,
};
use tg_tl::{enums as tl_enums, functions as tl_fns, types as tl_types};
use tracing::warn;

use super::{
    ChannelDifferenceOutcome, PostUpdateRpc, ReloadRequest, ReloadResponse, SessionAccess,
    UpdateEvent, UpdatePayload, UpdatesHandler, is_saved_state_rejected,
};
use crate::error::ApiError;
use crate::invoker::Invoker;
use crate::rpc::InvocationError;

/// Update containers kept while the account's difference is missing. The channel they come
/// through (`MtprotoRpc`) holds as many.
pub const MAX_HELD_UPDATES: usize = 1_024;

/// Channel updates kept for all channels whose own difference is missing.
pub const MAX_HELD_CHANNEL_UPDATES: usize = 2_048;

/// `updates.getChannelDifference` requests on their way at once; the others wait their turn.
pub const MAX_CHANNEL_REQUESTS: usize = 16;

/// Reload requests (pinned chats, folders, one chat, privacy) on their way at once.
pub const MAX_RELOAD_REQUESTS: usize = 16;

/// `updates.getState` that failed is asked for again after 1, 2, 4… seconds, at most this long,
/// like a failed difference.
const MAX_STATE_RETRY_SECS: u64 = tg_data::FAIL_DIFF_MAX_BACKOFF_SECS;

/// Slices of one range difference, against a server that never says "final".
const MAX_RANGE_SLICES: usize = 32;

/// What a request belongs to. At most one request per lane is on its way.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UpdatesLane(Lane);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Lane {
    /// `updates.getState` and `updates.getDifference` of the account.
    Common,
    /// `updates.getChannelDifference` of one channel, its range requests included.
    Channel(ChannelId),
    Reload(PostUpdateRpc),
}

/// A request to send beside the loop.
#[derive(Debug)]
pub struct UpdatesRequest {
    id: RequestId,
    body: RequestBody,
}

/// The answer to an [`UpdatesRequest`].
#[derive(Debug)]
pub struct UpdatesResponse {
    id: RequestId,
    body: ResponseBody,
}

/// Names one [`UpdatesRequest`]: its lane and which request of that lane it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestId {
    lane: UpdatesLane,
    ticket: u64,
    /// The request belongs to the startup catch-up, see [`UpdatesHandler::set_startup_catch_up`].
    catch_up: bool,
}

impl RequestId {
    /// The lane of the request.
    #[must_use]
    pub const fn lane(&self) -> &UpdatesLane {
        &self.lane
    }

    /// Whether the request belongs to the startup catch-up.
    #[must_use]
    pub const fn is_startup_catch_up(&self) -> bool {
        self.catch_up
    }
}

#[derive(Debug)]
enum RequestBody {
    State {
        then_difference: bool,
    },
    Difference(tl_fns::updates::GetDifference),
    ChannelDifference(Box<tl_fns::updates::GetChannelDifference>),
    ChannelRange {
        req: Box<tl_fns::updates::GetChannelDifference>,
        range: ChannelRange,
    },
    Reload(Box<ReloadRequest>),
}

#[derive(Debug)]
enum ResponseBody {
    State {
        result: Result<tl_types::updates::State, InvocationError>,
        then_difference: bool,
    },
    Difference(Box<Result<tl_enums::updates::Difference, InvocationError>>),
    ChannelDifference {
        request_pts: i32,
        result: Box<Result<tl_enums::updates::ChannelDifference, InvocationError>>,
    },
    ChannelRange {
        request_pts: i32,
        range: ChannelRange,
        result: Box<Result<tl_enums::updates::ChannelDifference, InvocationError>>,
    },
    Reload(Box<ReloadResponse>),
}

/// The range request after `updates.channelDifferenceTooLong`, and how that answer ended: the
/// channel gets its new `pts` when the range is applied too.
#[derive(Debug, Clone, Copy)]
struct ChannelRange {
    from: MsgId,
    till: MsgId,
    slices_left: usize,
    new_pts: Option<i32>,
    is_final: bool,
    timeout: Option<i32>,
}

impl UpdatesRequest {
    /// Names this request, for the caller's bookkeeping.
    #[must_use]
    pub const fn id(&self) -> &RequestId {
        &self.id
    }

    /// Sends the request and waits for the server. Needs neither the handler nor the session.
    pub async fn send<I: Invoker>(self, invoker: &I) -> UpdatesResponse {
        let body = match self.body {
            RequestBody::State { then_difference } => ResponseBody::State {
                result: invoker.updates_get_state().await,
                then_difference,
            },
            RequestBody::Difference(req) => {
                ResponseBody::Difference(Box::new(invoker.updates_get_difference(req).await))
            }
            RequestBody::ChannelDifference(req) => ResponseBody::ChannelDifference {
                request_pts: req.pts,
                result: Box::new(invoker.updates_get_channel_difference(*req).await),
            },
            RequestBody::ChannelRange { req, range } => ResponseBody::ChannelRange {
                request_pts: req.pts,
                range,
                result: Box::new(invoker.updates_get_channel_difference(*req).await),
            },
            RequestBody::Reload(req) => ResponseBody::Reload(Box::new(req.send(invoker).await)),
        };
        UpdatesResponse { id: self.id, body }
    }
}

/// Something that arrived while the account's difference was missing.
#[derive(Debug)]
enum HeldUpdate {
    Updates(Box<tl_enums::Updates>),
    Pts {
        channel_id: Option<ChannelId>,
        pts: i32,
        pts_count: i32,
    },
}

/// What arrived for one channel while its difference was missing.
#[derive(Debug, Default)]
struct HeldChannel {
    updates: VecDeque<ChannelUpdateEnvelope<UpdatePayload>>,
    /// Some were dropped: ask for the difference once more.
    overflow: bool,
    /// The newest `pts` an `updateChannelTooLong` named.
    too_long_pts: Option<i32>,
}

/// The next try of `updates.getState`.
#[derive(Debug, Clone, Copy)]
struct StateRetry {
    /// `None` while the try is on its way.
    at_ms: Option<u64>,
    /// The pause after the next failure.
    next_pause_secs: u64,
    then_difference: bool,
}

/// State of a handler whose requests run beside the loop.
#[derive(Debug, Default)]
pub(super) struct Background {
    next_ticket: u64,
    outbox: VecDeque<UpdatesRequest>,
    /// The current request of each lane, waiting in `outbox` or on its way.
    current: HashMap<UpdatesLane, u64>,
    /// Lanes asked for again while their request was on its way.
    repeat: HashSet<UpdatesLane>,
    /// Lanes with a new or repeated request since [`UpdatesHandler::take_touched_lanes`].
    touched: HashSet<UpdatesLane>,
    channel_requests: usize,
    reload_requests: usize,
    held: VecDeque<HeldUpdate>,
    held_overflow: bool,
    /// Where the rest of an interrupted batch goes: before everything that arrived later.
    held_front: usize,
    held_channels: HashMap<ChannelId, HeldChannel>,
    held_channel_updates: usize,
    /// The server started a new session while a request of the account was on its way: `seq` of
    /// that answer counts the old session's updates.
    seq_is_old: bool,
    /// The account's lane resumes from a saved state; the server may reject that state.
    resuming: bool,
    /// The account's current request is `updates.getState`.
    asking_state: bool,
    /// … and a difference follows it.
    state_then_difference: bool,
    /// `updates.getState` failed and is asked for again.
    state_retry: Option<StateRetry>,
    /// The update being handled is the answer to one of our own requests.
    answering: bool,
    /// Lanes whose request of the startup catch-up failed: the retry belongs to it as well.
    catch_up_failed: HashSet<UpdatesLane>,
}

impl UpdatesHandler {
    /// A handler that hands its requests out instead of waiting for them, see the module text.
    #[must_use]
    pub fn in_background() -> Self {
        Self {
            background: Some(Box::default()),
            ..Self::new()
        }
    }

    pub(super) const fn is_background(&self) -> bool {
        self.background.is_some()
    }

    /// Starts the startup sync: resumes from `saved` with `updates.getDifference`, or asks for
    /// `updates.getState` and, with `then_difference`, for the difference after it.
    pub async fn start_sync<I: Invoker, A: SessionAccess>(
        &mut self,
        invoker: &I,
        session: &mut A,
        saved: Option<&PersistedUpdatesState>,
        then_difference: bool,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        self.startup_catch_up = true;
        let result = match saved.filter(|state| state.is_valid()) {
            Some(state) => {
                self.machine.restore_persisted_state(state, now_ms);
                if let Some(bg) = self.background.as_mut() {
                    bg.resuming = true;
                }
                self.on_new_session_created(invoker, session, now_ms).await
            }
            None => {
                self.enqueue(Lane::Common, RequestBody::State { then_difference });
                Ok(())
            }
        };
        self.startup_catch_up = false;
        result
    }

    /// The next request to send now, if there is one. Every request handed out must come back
    /// through [`Self::finish_request`] or [`Self::abandon_request`].
    pub fn next_request(&mut self) -> Option<UpdatesRequest> {
        let bg = self.background.as_mut()?;
        let current = &bg.current;
        bg.outbox
            .retain(|r| current.get(&r.id.lane) == Some(&r.id.ticket));
        let channels_full = bg.channel_requests >= MAX_CHANNEL_REQUESTS;
        let reloads_full = bg.reload_requests >= MAX_RELOAD_REQUESTS;
        let next = bg.outbox.iter().position(|r| match r.id.lane.0 {
            Lane::Common => true,
            Lane::Channel(_) => !channels_full,
            Lane::Reload(_) => !reloads_full,
        })?;
        let request = bg.outbox.remove(next)?;
        match request.id.lane.0 {
            Lane::Common => {}
            Lane::Channel(_) => bg.channel_requests += 1,
            Lane::Reload(_) => bg.reload_requests += 1,
        }
        Some(request)
    }

    /// Whether the answer to `id` is still wanted. If not, the request may be cancelled.
    #[must_use]
    pub fn is_current(&self, id: &RequestId) -> bool {
        self.background
            .as_ref()
            .is_some_and(|bg| bg.current.get(&id.lane) == Some(&id.ticket))
    }

    /// Whether a request of `lane` is waiting to be sent or on its way.
    #[must_use]
    pub fn is_lane_busy(&self, lane: &UpdatesLane) -> bool {
        self.background
            .as_ref()
            .is_some_and(|bg| bg.current.contains_key(lane))
    }

    /// Whether `updates.getState` or `updates.getDifference` of the account is on its way.
    #[must_use]
    pub fn is_syncing(&self) -> bool {
        self.is_lane_busy(&UpdatesLane(Lane::Common))
    }

    /// The lanes that got a request (or a repeat of one) since the last call.
    pub fn take_touched_lanes(&mut self) -> HashSet<UpdatesLane> {
        self.background
            .as_mut()
            .map(|bg| std::mem::take(&mut bg.touched))
            .unwrap_or_default()
    }

    /// Applies an answer. An answer nobody waits for any more is dropped.
    pub async fn finish_request<I: Invoker, A: SessionAccess>(
        &mut self,
        invoker: &I,
        session: &mut A,
        response: UpdatesResponse,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        let UpdatesResponse { id, body } = response;
        let Some(repeat) = self.end_request(&id) else {
            return Ok(());
        };
        let live = std::mem::replace(&mut self.startup_catch_up, id.catch_up);
        let result = match (body, &id.lane.0) {
            (
                ResponseBody::State {
                    result,
                    then_difference,
                },
                _,
            ) => {
                self.finish_state(invoker, session, result, then_difference, now_ms)
                    .await
            }
            (ResponseBody::Difference(result), _) => {
                self.finish_difference(invoker, session, *result, now_ms)
                    .await
            }
            (
                ResponseBody::ChannelDifference {
                    request_pts,
                    result,
                },
                Lane::Channel(channel_id),
            ) => {
                self.finish_channel_difference(
                    invoker,
                    session,
                    *channel_id,
                    request_pts,
                    *result,
                    now_ms,
                )
                .await
            }
            (
                ResponseBody::ChannelRange {
                    request_pts,
                    range,
                    result,
                },
                Lane::Channel(channel_id),
            ) => {
                self.finish_channel_range(
                    invoker,
                    session,
                    *channel_id,
                    request_pts,
                    range,
                    *result,
                    now_ms,
                )
                .await
            }
            (ResponseBody::Reload(response), Lane::Reload(rpc)) => {
                let rpc = rpc.clone();
                self.apply_reload(session, &rpc, *response, now_ms).await;
                Ok(())
            }
            _ => Ok(()),
        };
        self.startup_catch_up = live;
        if result.is_err() {
            self.note_catch_up_failed(&id);
        }
        if repeat && !self.is_lane_busy(&id.lane) {
            self.repeat_lane(invoker, session, &id.lane.0, now_ms)
                .await?;
        } else if repeat
            && let Some(bg) = self.background.as_mut()
            && bg
                .outbox
                .iter()
                .any(|r| r.id.lane == id.lane && matches!(r.body, RequestBody::ChannelRange { .. }))
        {
            // The next slice brings what is newer; a range request only checks older messages.
            bg.repeat.insert(id.lane.clone());
        }
        result
    }

    /// The request `id` ended without an answer (its task failed or was cancelled): a
    /// difference is asked for again after the usual delay.
    pub fn abandon_request(&mut self, id: &RequestId, now_ms: u64) {
        let asking_state = self.background.as_ref().is_some_and(|bg| bg.asking_state);
        if self.end_request(id).is_none() {
            return;
        }
        self.note_catch_up_failed(id);
        match id.lane.0 {
            Lane::Common if asking_state => {
                let then_difference = self
                    .background
                    .as_ref()
                    .is_some_and(|bg| bg.state_then_difference);
                self.retry_state_later(then_difference, now_ms);
            }
            Lane::Common => self.machine.on_difference_fail(now_ms),
            Lane::Channel(channel_id) => {
                self.machine.on_channel_difference_fail(channel_id, now_ms);
            }
            Lane::Reload(_) => {}
        }
    }

    fn note_catch_up_failed(&mut self, id: &RequestId) {
        if id.catch_up
            && let Some(bg) = self.background.as_mut()
        {
            bg.catch_up_failed.insert(id.lane.clone());
        }
    }

    /// Books the end of a request. `None` if it is not the current one of its lane, otherwise
    /// whether the lane was asked for again meanwhile.
    fn end_request(&mut self, id: &RequestId) -> Option<bool> {
        let bg = self.background.as_mut()?;
        match id.lane.0 {
            Lane::Common => {}
            Lane::Channel(_) => bg.channel_requests = bg.channel_requests.saturating_sub(1),
            Lane::Reload(_) => bg.reload_requests = bg.reload_requests.saturating_sub(1),
        }
        if bg.current.get(&id.lane) != Some(&id.ticket) {
            return None;
        }
        bg.current.remove(&id.lane);
        bg.held_front = 0;
        Some(bg.repeat.remove(&id.lane))
    }

    async fn repeat_lane<I: Invoker, A: SessionAccess>(
        &mut self,
        invoker: &I,
        session: &mut A,
        lane: &Lane,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        // After a failure the machine still counts as requesting: the retry with its delay is
        // the repeat.
        let actions = match lane {
            Lane::Common => self.machine.on_updates_too_long(now_ms),
            Lane::Channel(channel_id) => {
                self.machine.on_channel_too_long(*channel_id, None, now_ms)
            }
            Lane::Reload(rpc) => {
                self.request_reload(session.get().await, rpc.clone());
                return Ok(());
            }
        };
        self.process_actions(invoker, session, actions, now_ms)
            .await
    }

    fn enqueue(&mut self, lane: Lane, body: RequestBody) {
        let catch_up = self.startup_catch_up;
        let Some(bg) = self.background.as_mut() else {
            return;
        };
        if lane == Lane::Common {
            bg.seq_is_old = false;
            bg.asking_state = matches!(body, RequestBody::State { .. });
            bg.state_then_difference = matches!(
                body,
                RequestBody::State {
                    then_difference: true
                }
            );
        }
        bg.next_ticket += 1;
        let lane = UpdatesLane(lane);
        let id = RequestId {
            catch_up: bg.catch_up_failed.remove(&lane) || catch_up,
            lane,
            ticket: bg.next_ticket,
        };
        bg.current.insert(id.lane.clone(), id.ticket);
        bg.touched.insert(id.lane.clone());
        bg.outbox.push_back(UpdatesRequest { id, body });
    }

    /// Asks for `lane` once more after its request that is on its way, if there is one.
    fn repeat_after_current(&mut self, lane: Lane) -> bool {
        let Some(bg) = self.background.as_mut() else {
            return false;
        };
        let lane = UpdatesLane(lane);
        if !bg.current.contains_key(&lane) {
            return false;
        }
        bg.repeat.insert(lane.clone());
        bg.touched.insert(lane);
        true
    }

    // --- The account's lane -----------------------------------------------------------------

    pub(super) fn enqueue_difference(&mut self, req: tl_fns::updates::GetDifference) {
        self.enqueue(Lane::Common, RequestBody::Difference(req));
    }

    /// The account's difference was asked for while it is missing already.
    pub(super) fn repeat_difference(&mut self, new_session: bool) {
        if self.repeat_after_current(Lane::Common)
            && new_session
            && let Some(bg) = self.background.as_mut()
        {
            bg.seq_is_old = true;
        }
    }

    /// Channels whose difference is on its way, among those that are open.
    pub(super) fn repeat_active_channels(&mut self) {
        for channel_id in self.machine.active_channels() {
            self.repeat_after_current(Lane::Channel(channel_id));
        }
    }

    async fn finish_state<I: Invoker, A: SessionAccess>(
        &mut self,
        invoker: &I,
        session: &mut A,
        result: Result<tl_types::updates::State, InvocationError>,
        then_difference: bool,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        let mut state = match result {
            Ok(state) => state,
            Err(err) => {
                self.retry_state_later(then_difference, now_ms);
                return Err(ApiError::Invocation(err));
            }
        };
        let retried = self
            .background
            .as_mut()
            .is_some_and(|bg| bg.state_retry.take().is_some());
        let reload = retried || self.holds_updates_counted_by(state.pts);
        if self.take_seq_is_old() {
            state.seq = 0;
        }
        self.initialize_with_state(invoker, session, &state, now_ms)
            .await?;
        if reload {
            // This state counts what arrived since it was first asked for, so the updates kept
            // meanwhile are skipped as old: the chats have to be loaded again to show them.
            self.events
                .push(UpdateEvent::DifferenceTooLong { pts: state.pts });
        }
        if then_difference {
            self.on_new_session_created(invoker, session, now_ms)
                .await?;
        }
        Ok(())
    }

    /// Whether something was kept that an `updates.getState` with `state_pts` has counted. What is
    /// newer than the state is applied after it. The state does not tell the `pts` of channels, so
    /// theirs always count.
    fn holds_updates_counted_by(&self, state_pts: i32) -> bool {
        let is_counted = |update: &tl_enums::Update| {
            super::common_pts_of(update).is_some_and(|(pts, _)| pts <= state_pts)
                || super::channel_pts_of(update).is_some()
        };
        self.background.as_ref().is_some_and(|bg| {
            bg.held_overflow
                || bg.held.iter().any(|held| match held {
                    HeldUpdate::Pts { .. } => false,
                    HeldUpdate::Updates(updates) => match &**updates {
                        tl_enums::Updates::UpdateShortMessage(u) => u.pts <= state_pts,
                        tl_enums::Updates::UpdateShortChatMessage(u) => u.pts <= state_pts,
                        tl_enums::Updates::UpdateShort(u) => is_counted(&u.update),
                        tl_enums::Updates::Updates(u) => u.updates.iter().any(is_counted),
                        tl_enums::Updates::Combined(u) => u.updates.iter().any(is_counted),
                        tl_enums::Updates::TooLong
                        | tl_enums::Updates::UpdateShortSentMessage(_) => false,
                    },
                })
        })
    }

    fn retry_state_later(&mut self, then_difference: bool, now_ms: u64) {
        let Some(bg) = self.background.as_mut() else {
            return;
        };
        let pause = bg.state_retry.map_or(1, |retry| retry.next_pause_secs);
        bg.state_retry = Some(StateRetry {
            at_ms: Some(now_ms.saturating_add(pause * 1_000)),
            next_pause_secs: (pause * 2).min(MAX_STATE_RETRY_SECS),
            then_difference,
        });
    }

    /// When `updates.getState` has to be asked for again.
    pub(super) fn state_retry_deadline(&self) -> Option<u64> {
        self.background.as_ref()?.state_retry?.at_ms
    }

    /// Asks for `updates.getState` again when its pause is over.
    pub(super) fn retry_state_if_due(&mut self, now_ms: u64) {
        if self.state_retry_deadline().is_none_or(|at| at > now_ms) {
            return;
        }
        let Some(retry) = self
            .background
            .as_mut()
            .and_then(|bg| bg.state_retry.as_mut())
        else {
            return;
        };
        retry.at_ms = None;
        let then_difference = retry.then_difference;
        // Still the startup: what its difference brings is not new.
        let live = std::mem::replace(&mut self.startup_catch_up, true);
        self.enqueue(Lane::Common, RequestBody::State { then_difference });
        self.startup_catch_up = live;
    }

    async fn finish_difference<I: Invoker, A: SessionAccess>(
        &mut self,
        invoker: &I,
        session: &mut A,
        result: Result<tl_enums::updates::Difference, InvocationError>,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        let mut diff = match result {
            Ok(diff) => diff,
            Err(err) => {
                let err = ApiError::Invocation(err);
                if let Some(bg) = self.background.as_mut()
                    && bg.resuming
                    && is_saved_state_rejected(&err)
                {
                    // No retry of the difference: it would replace this request.
                    bg.resuming = false;
                    self.enqueue(
                        Lane::Common,
                        RequestBody::State {
                            then_difference: false,
                        },
                    );
                    return Ok(());
                }
                self.machine.on_difference_fail(now_ms);
                return Err(err);
            }
        };
        if self.take_seq_is_old() {
            clear_seq(&mut diff);
        }
        let outcome = {
            let session = session.get().await;
            self.apply_difference(session, diff, now_ms)
        };
        self.execute_post_update_rpcs(invoker, session, outcome.post_rpcs, now_ms)
            .await;
        self.process_actions(invoker, session, outcome.deferred, now_ms)
            .await?;
        match outcome.next {
            Some(req) => self.enqueue_difference(req),
            None => {
                if let Some(bg) = self.background.as_mut() {
                    bg.resuming = false;
                }
            }
        }
        Ok(())
    }

    fn take_seq_is_old(&mut self) -> bool {
        self.background
            .as_mut()
            .is_some_and(|bg| std::mem::take(&mut bg.seq_is_old))
    }

    /// Restores a saved state while requests may be on their way. Their answers belong to the
    /// state that is gone: they are dropped, and the differences among them are asked for from
    /// the restored state.
    pub async fn restore_state_in_background<I: Invoker, A: SessionAccess>(
        &mut self,
        invoker: &I,
        session: &mut A,
        state: &PersistedUpdatesState,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        let mut channels = Vec::new();
        let mut common = false;
        if let Some(bg) = self.background.as_mut() {
            // The restored state is the answer to `updates.getState`; a difference that was
            // asked for is still missing.
            common = bg.end_lane(Lane::Common) && !bg.asking_state;
            bg.resuming = false;
            bg.seq_is_old = false;
            bg.state_retry = None;
            // The machine starts anew only for the channels the state names.
            for &channel_id in state.channel_pts.keys() {
                if bg.end_lane(Lane::Channel(channel_id)) {
                    channels.push(channel_id);
                }
            }
        }
        self.machine.restore_persisted_state(state, now_ms);
        let mut actions = Vec::new();
        if common {
            actions.extend(self.machine.on_new_session_created());
        }
        for channel_id in channels {
            actions.extend(self.machine.on_channel_too_long(channel_id, None, now_ms));
        }
        self.process_actions(invoker, session, actions, now_ms)
            .await
    }

    // --- The channels' lanes ----------------------------------------------------------------

    pub(super) fn enqueue_channel_difference(
        &mut self,
        channel_id: ChannelId,
        req: tl_fns::updates::GetChannelDifference,
    ) {
        self.enqueue(
            Lane::Channel(channel_id),
            RequestBody::ChannelDifference(Box::new(req)),
        );
    }

    async fn finish_channel_difference<I: Invoker, A: SessionAccess>(
        &mut self,
        invoker: &I,
        session: &mut A,
        channel_id: ChannelId,
        request_pts: i32,
        result: Result<tl_enums::updates::ChannelDifference, InvocationError>,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        let diff = match result {
            Ok(diff) => diff,
            Err(err) => {
                let session = session.get().await;
                return self.on_channel_difference_error(session, channel_id, err, now_ms);
            }
        };
        let outcome = {
            let session = session.get().await;
            self.apply_channel_difference(session, channel_id, request_pts, diff, now_ms)
        };
        match outcome {
            ChannelDifferenceOutcome::Applied { post_rpcs, actions } => {
                self.execute_post_update_rpcs(invoker, session, post_rpcs, now_ms)
                    .await;
                self.process_actions(invoker, session, actions, now_ms)
                    .await
            }
            ChannelDifferenceOutcome::TooLong {
                pts,
                is_final,
                timeout,
                range,
            } => {
                // The view reloads the end of the chat at once; the `pts` and what arrived
                // meanwhile wait for the range request, if one is needed.
                let session = session.get().await;
                session.invalidate_history_bottom(PeerId::from_channel(channel_id));
                session.reload_topics(PeerId::from_channel(channel_id));
                self.events.push(UpdateEvent::ChannelTooLong {
                    channel_id,
                    pts: pts.or_else(|| self.machine.channel_pts(channel_id)),
                });
                let range = range.map(|(from, till)| ChannelRange {
                    from,
                    till,
                    slices_left: MAX_RANGE_SLICES,
                    new_pts: pts,
                    is_final,
                    timeout,
                });
                match range {
                    Some(range) => {
                        self.request_channel_range(session, channel_id, request_pts, range)
                            .await;
                        Ok(())
                    }
                    None => {
                        self.end_too_long(
                            invoker, session, channel_id, pts, is_final, timeout, now_ms,
                        )
                        .await
                    }
                }
            }
        }
    }

    async fn request_channel_range<A: SessionAccess>(
        &mut self,
        session: &mut A,
        channel_id: ChannelId,
        pts: i32,
        mut range: ChannelRange,
    ) {
        range.slices_left -= 1;
        let req = super::channel_range_request(
            session.get().await,
            channel_id,
            pts,
            range.from,
            range.till,
        );
        self.enqueue(
            Lane::Channel(channel_id),
            RequestBody::ChannelRange {
                req: Box::new(req),
                range,
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_channel_range<I: Invoker, A: SessionAccess>(
        &mut self,
        invoker: &I,
        session: &mut A,
        channel_id: ChannelId,
        request_pts: i32,
        range: ChannelRange,
        result: Result<tl_enums::updates::ChannelDifference, InvocationError>,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        let next_pts = match result {
            Ok(diff) => {
                let session = session.get().await;
                self.apply_channel_range(session, channel_id, request_pts, diff, now_ms)
            }
            Err(err) => {
                warn!(channel_id = channel_id.0, error = %err, "channel range difference request failed");
                None
            }
        };
        if let Some(pts) = next_pts
            && range.slices_left > 0
        {
            self.request_channel_range(session, channel_id, pts, range)
                .await;
            return Ok(());
        }
        self.end_too_long(
            invoker,
            session,
            channel_id,
            range.new_pts,
            range.is_final,
            range.timeout,
            now_ms,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn end_too_long<I: Invoker, A: SessionAccess>(
        &mut self,
        invoker: &I,
        session: &mut A,
        channel_id: ChannelId,
        pts: Option<i32>,
        is_final: bool,
        timeout: Option<i32>,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        let mut actions = self
            .machine
            .on_channel_difference_too_long(channel_id, pts, is_final, timeout, now_ms);
        // The view was told when the answer came.
        actions.retain(|a| !matches!(a, UpdateAction::ChannelTooLongReset { .. }));
        self.process_actions(invoker, session, actions, now_ms)
            .await
    }

    /// Forgets a channel that is gone, with everything on its way or kept for it.
    pub(super) fn forget_channel(&mut self, channel_id: ChannelId) {
        self.machine.remove_channel(channel_id);
        if let Some(bg) = self.background.as_mut() {
            bg.end_lane(Lane::Channel(channel_id));
            if let Some(held) = bg.held_channels.remove(&channel_id) {
                bg.held_channel_updates -= held.updates.len();
            }
        }
    }

    // --- Reloads ----------------------------------------------------------------------------

    pub(super) fn request_reload(&mut self, session: &Session, rpc: PostUpdateRpc) {
        if self.repeat_after_current(Lane::Reload(rpc.clone())) {
            return;
        }
        if let Some(request) = ReloadRequest::prepare(session, &rpc) {
            self.enqueue(Lane::Reload(rpc), RequestBody::Reload(Box::new(request)));
        }
    }

    // --- What arrives while a difference is missing -------------------------------------------

    /// Whether updates of `channel_id` have to wait for its difference.
    pub(super) fn is_channel_held(&self, channel_id: ChannelId) -> bool {
        self.is_background() && self.machine.channel_requesting(channel_id)
    }

    /// Keeps `updates` until the account's difference is applied. What does not depend on their
    /// order is applied now, as tdesktop does with an answer that comes at such a time
    /// (`Updates::applyUpdates`): users, chats and the server ids of sent messages. Those parts
    /// and the ones applied by `extract_force_logouts_and_group_call_updates` are taken out, so
    /// that nothing is applied twice.
    pub(super) fn hold_updates(
        &mut self,
        session: &mut Session,
        mut updates: tl_enums::Updates,
        sent_random_id: Option<i64>,
        now_ms: u64,
    ) {
        self.machine.mark_ping_sent(now_ms);
        match &mut updates {
            tl_enums::Updates::TooLong => {
                self.repeat_difference(false);
                return;
            }
            tl_enums::Updates::UpdateShort(s) => {
                let mut update = vec![s.update.clone()];
                self.take_independent_parts(session, &mut update, &[], &[], now_ms);
                if update.is_empty() {
                    return;
                }
            }
            tl_enums::Updates::Updates(u) => {
                self.take_independent_parts(session, &mut u.updates, &u.users, &u.chats, now_ms);
            }
            tl_enums::Updates::Combined(u) => {
                self.take_independent_parts(session, &mut u.updates, &u.users, &u.chats, now_ms);
            }
            tl_enums::Updates::UpdateShortSentMessage(s) => {
                self.apply_short_sent(session, s, sent_random_id);
            }
            tl_enums::Updates::UpdateShortMessage(_)
            | tl_enums::Updates::UpdateShortChatMessage(_) => {}
        }
        self.hold(HeldUpdate::Updates(Box::new(updates)));
    }

    fn take_independent_parts(
        &mut self,
        session: &mut Session,
        updates: &mut Vec<tl_enums::Update>,
        users: &[tl_enums::User],
        chats: &[tl_enums::Chat],
        now_ms: u64,
    ) {
        crate::convert::apply_tl_users_and_chats(session, users, chats);
        self.apply_convert_to_scheduled_on_send(session, updates);
        for update in &*updates {
            if let tl_enums::Update::MessageID(m) = update {
                self.apply_message_id(session, m.random_id, MsgId(i64::from(m.id)));
            }
        }
        updates.retain(|update| {
            if matches!(update, tl_enums::Update::MessageID(_)) || is_applied_at_once(update) {
                return false;
            }
            if !self.show_own_change(session, update, now_ms) {
                return true;
            }
            let (channel_id, (pts, pts_count)) = match super::channel_pts_of(update) {
                Some((channel_id, pts, pts_count)) => (Some(channel_id), (pts, pts_count)),
                None => (None, super::common_pts_of(update).unwrap_or_default()),
            };
            self.hold_pts(channel_id, pts, pts_count);
            false
        });
    }

    /// An answer that has to wait still shows what the user did: the caller reads the sent or
    /// edited message, or the new reactions, from the session as soon as the answer is handled.
    /// Returns `true` if only the `pts` of `update` is left to apply.
    ///
    /// Edits and updates without a `pts` set a state. They keep their place among what waits as
    /// well: the difference, or an update that arrived before the answer, may bring an older one.
    pub(super) fn show_own_change(
        &mut self,
        session: &mut Session,
        update: &tl_enums::Update,
        now_ms: u64,
    ) -> bool {
        if !self.background.as_ref().is_some_and(|bg| bg.answering) {
            return false;
        }
        let (message, is_edit) = match update {
            tl_enums::Update::NewMessage(u) => (&u.message, false),
            tl_enums::Update::NewChannelMessage(u) => (&u.message, false),
            tl_enums::Update::EditMessage(u) => (&u.message, true),
            tl_enums::Update::EditChannelMessage(u) => (&u.message, true),
            tl_enums::Update::ChannelTooLong(_) => return false,
            update => {
                let is_ordered = super::common_pts_of(update).is_some()
                    || super::channel_pts_of(update).is_some()
                    || super::qts_of(update).is_some();
                if !is_ordered
                    && let Some(rpc) = self.apply_confirmed_update(session, update.clone(), now_ms)
                {
                    self.request_reload(session, rpc);
                }
                return false;
            }
        };
        let is_own = match message {
            tl_enums::Message::Message(m) => m.out,
            tl_enums::Message::Service(m) => m.out,
            tl_enums::Message::Empty(_) => false,
        };
        if !is_own || !crate::convert::message_peer_loaded(session, message) {
            return false;
        }
        let _ = self.apply_confirmed_update(session, update.clone(), now_ms);
        !is_edit
    }

    /// [`Self::handle_updates`] for the answer to one of our own requests. If it has to wait for
    /// a difference, what the user did shows at once and only its `pts` waits.
    pub async fn handle_answer<I: Invoker, A: SessionAccess>(
        &mut self,
        invoker: &I,
        session: &mut A,
        updates: tl_enums::Updates,
        sent_random_id: Option<i64>,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        if let Some(bg) = self.background.as_mut() {
            bg.answering = true;
        }
        let result = self
            .handle_updates(invoker, session, updates, sent_random_id, now_ms)
            .await;
        if let Some(bg) = self.background.as_mut() {
            bg.answering = false;
        }
        result
    }

    /// `(pts, pts_count)` of the answer to a deletion that is applied to the session already. If
    /// it has to wait, the deletion waits with it: a difference asked for earlier may bring the
    /// messages back.
    #[allow(clippy::too_many_arguments)]
    pub async fn apply_deleted_messages<I: Invoker, A: SessionAccess>(
        &mut self,
        invoker: &I,
        session: &mut A,
        channel_id: Option<ChannelId>,
        ids: &[MsgId],
        pts: i32,
        pts_count: i32,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        let common = self.is_background() && self.machine.requesting_difference();
        if common || channel_id.is_some_and(|id| self.is_channel_held(id)) {
            let messages = ids
                .iter()
                .filter_map(|id| i32::try_from(id.0).ok())
                .collect();
            let update = match channel_id {
                Some(channel_id) => {
                    tl_enums::Update::DeleteChannelMessages(tl_types::UpdateDeleteChannelMessages {
                        channel_id: channel_id.to_tl(),
                        messages,
                        pts,
                        pts_count,
                    })
                }
                None => tl_enums::Update::DeleteMessages(tl_types::UpdateDeleteMessages {
                    messages,
                    pts,
                    pts_count,
                }),
            };
            let updates = tl_enums::Updates::UpdateShort(tl_types::UpdateShort { update, date: 0 });
            return self
                .handle_updates(invoker, session, updates, None, now_ms)
                .await;
        }
        match channel_id {
            Some(channel_id) => {
                self.apply_channel_pts(invoker, session, channel_id, pts, pts_count, now_ms)
                    .await
            }
            None => {
                self.apply_pts_only(invoker, session, None, pts, pts_count, now_ms)
                    .await
            }
        }
    }

    /// Keeps the `pts` of a request's answer until the account's difference is applied.
    pub(super) fn hold_pts(&mut self, channel_id: Option<ChannelId>, pts: i32, pts_count: i32) {
        self.hold(HeldUpdate::Pts {
            channel_id,
            pts,
            pts_count,
        });
    }

    fn hold(&mut self, update: HeldUpdate) {
        let Some(bg) = self.background.as_mut() else {
            return;
        };
        if bg.held_overflow {
            return;
        }
        if bg.held.len() >= MAX_HELD_UPDATES {
            warn!(
                "too many updates while updates.getDifference is missing; it will be asked for again"
            );
            bg.held.clear();
            bg.held_overflow = true;
            return;
        }
        bg.held.push_back(update);
    }

    /// A batch asked for a difference in the middle: its rest goes before everything that
    /// arrived later.
    pub(super) fn hold_rest_of_batch(
        &mut self,
        updates: Vec<tl_enums::Update>,
        users: Vec<tl_enums::User>,
        chats: Vec<tl_enums::Chat>,
    ) {
        if updates.is_empty() {
            return;
        }
        let date = self.machine.date();
        if let Some(bg) = self.background.as_mut() {
            let at = bg.held_front.min(bg.held.len());
            // The batch was counted when it arrived, so this may go one over the limit.
            bg.held.insert(
                at,
                HeldUpdate::Updates(Box::new(tl_enums::Updates::Updates(tl_types::Updates {
                    updates,
                    users,
                    chats,
                    date,
                    seq: 0,
                }))),
            );
            bg.held_front = at + 1;
        }
    }

    pub(super) fn start_batch(&mut self) {
        if let Some(bg) = self.background.as_mut() {
            bg.held_front = 0;
        }
    }

    /// Keeps a channel's update until the channel's difference is applied.
    pub(super) fn hold_channel_update(&mut self, envelope: ChannelUpdateEnvelope<UpdatePayload>) {
        let Some(bg) = self.background.as_mut() else {
            return;
        };
        let full = bg.held_channel_updates >= MAX_HELD_CHANNEL_UPDATES;
        let held = bg.held_channels.entry(envelope.channel_id).or_default();
        if held.overflow {
            return;
        }
        if full {
            warn!(
                channel_id = envelope.channel_id.0,
                "too many updates while channel differences are missing"
            );
            bg.held_channel_updates -= held.updates.len();
            held.updates = VecDeque::new();
            held.overflow = true;
            return;
        }
        held.updates.push_back(envelope);
        bg.held_channel_updates += 1;
    }

    /// `updateChannelTooLong` for a channel whose difference is missing already.
    pub(super) fn hold_channel_too_long(&mut self, channel_id: ChannelId, pts: Option<i32>) {
        match pts {
            None => {
                self.repeat_after_current(Lane::Channel(channel_id));
            }
            Some(pts) => {
                if let Some(bg) = self.background.as_mut() {
                    let held = bg.held_channels.entry(channel_id).or_default();
                    held.too_long_pts = held.too_long_pts.max(Some(pts));
                }
            }
        }
    }

    /// Whether [`Self::replay_held`] has something to do.
    #[must_use]
    pub fn has_replay(&self) -> bool {
        let Some(bg) = self.background.as_ref() else {
            return false;
        };
        (!self.machine.requesting_difference() && (bg.held_overflow || !bg.held.is_empty()))
            || self.replay_channel().is_some()
    }

    fn replay_channel(&self) -> Option<ChannelId> {
        self.background.as_ref().and_then(|bg| {
            bg.held_channels
                .keys()
                .copied()
                .find(|&id| !self.machine.channel_requesting(id))
        })
    }

    /// Applies the oldest kept update whose difference has been applied. Call it until
    /// [`Self::has_replay`] says there is nothing left, before anything newer is handled.
    pub async fn replay_held<I: Invoker, A: SessionAccess>(
        &mut self,
        invoker: &I,
        session: &mut A,
        now_ms: u64,
    ) -> Result<(), ApiError> {
        if !self.machine.requesting_difference()
            && let Some(bg) = self.background.as_mut()
        {
            if std::mem::take(&mut bg.held_overflow) {
                let actions = self.machine.on_updates_too_long(now_ms);
                return self
                    .process_actions(invoker, session, actions, now_ms)
                    .await;
            }
            match bg.held.pop_front() {
                Some(HeldUpdate::Updates(updates)) => {
                    return self
                        .handle_updates(invoker, session, *updates, None, now_ms)
                        .await;
                }
                Some(HeldUpdate::Pts {
                    channel_id,
                    pts,
                    pts_count,
                }) => {
                    return self
                        .apply_pts_only(invoker, session, channel_id, pts, pts_count, now_ms)
                        .await;
                }
                None => {}
            }
        }
        let Some(channel_id) = self.replay_channel() else {
            return Ok(());
        };
        let Some(bg) = self.background.as_mut() else {
            return Ok(());
        };
        let Some(held) = bg.held_channels.get_mut(&channel_id) else {
            return Ok(());
        };
        let actions = if let Some(envelope) = held.updates.pop_front() {
            bg.held_channel_updates -= 1;
            self.machine
                .on_channel_update_from_difference(envelope, now_ms)
        } else {
            let HeldChannel {
                overflow,
                too_long_pts,
                ..
            } = bg.held_channels.remove(&channel_id).unwrap_or_default();
            if overflow {
                self.machine.on_channel_too_long(channel_id, None, now_ms)
            } else if too_long_pts.is_some() {
                self.machine
                    .on_channel_too_long(channel_id, too_long_pts, now_ms)
            } else {
                Vec::new()
            }
        };
        self.process_actions(invoker, session, actions, now_ms)
            .await
    }
}

impl Background {
    /// The current request of `lane` is not wanted any more. Returns whether there was one.
    fn end_lane(&mut self, lane: Lane) -> bool {
        let lane = UpdatesLane(lane);
        self.repeat.remove(&lane);
        self.current.remove(&lane).is_some()
    }
}

/// `extract_force_logouts_and_group_call_updates` has applied these.
fn is_applied_at_once(update: &tl_enums::Update) -> bool {
    match update {
        tl_enums::Update::ServiceNotification(n) => n.r#type.starts_with("AUTH_KEY_DROP_"),
        tl_enums::Update::GroupCallParticipants(_) | tl_enums::Update::GroupCallChainBlocks(_) => {
            true
        }
        _ => false,
    }
}

fn clear_seq(diff: &mut tl_enums::updates::Difference) {
    let state = match diff {
        tl_enums::updates::Difference::Empty(e) => {
            e.seq = 0;
            return;
        }
        tl_enums::updates::Difference::Difference(d) => &mut d.state,
        tl_enums::updates::Difference::Slice(s) => &mut s.intermediate_state,
        tl_enums::updates::Difference::TooLong(_) => return,
    };
    let tl_enums::updates::State::State(state) = state;
    state.seq = 0;
}
