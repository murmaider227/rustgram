//! The updates path beside the actor loop (TGB-3442).
//!
//! [`UpdatesHandler`] hands out `updates.getState`, `updates.getDifference`,
//! `updates.getChannelDifference` and the reloads an update asks for as [`UpdatesRequest`]s.
//! They run as tasks here and their answers come back to the loop, so opening a chat, sending
//! and reading go on while the server is slow with them. The order of updates and what is kept
//! meanwhile is the handler's business (`tg_api::updates::background`).
//!
//! [`UpdatesHandler`]: tg_api::UpdatesHandler
//! [`UpdatesRequest`]: tg_api::updates::UpdatesRequest

use std::collections::HashSet;

use tg_api::updates::{RequestId, SharedSession, UpdatesLane, UpdatesResponse};
use tg_api::{ApiError, RpcClient};
use tg_tl::enums as tl_enums;
use tokio::sync::broadcast::error::TryRecvError;
use tokio::sync::oneshot;
use tokio::task::{AbortHandle, Id, JoinError};
use tracing::warn;

use super::{
    SessionAccess, SessionActor, SessionEvent, fatal_auth_error,
    increment_unread_for_new_incoming_messages, tl_fns, unauthorized_logout,
};
use crate::error::{Result, SessionError};

/// A request of the updates path on its way.
pub(super) struct RunningUpdatesRequest {
    id: RequestId,
    task: AbortHandle,
}

/// Who hears about the end of the requests that a call started.
pub(super) enum SyncReply {
    /// The startup: `ready` is set.
    Startup,
    Done(oneshot::Sender<Result<()>>),
    Woke {
        acted: bool,
        reply: oneshot::Sender<Result<bool>>,
    },
    Edited {
        updates: Box<tl_enums::Updates>,
        reply: oneshot::Sender<Result<Option<tl_enums::Updates>>>,
    },
    /// `MESSAGE_NOT_MODIFIED`: the edit counts as done whatever the difference says.
    NotModified(oneshot::Sender<Result<Option<tl_enums::Updates>>>),
    /// A request of the send lane ([`super::LaneRequest`]).
    Answered {
        updates: Box<tl_enums::Updates>,
        reply: oneshot::Sender<Result<tl_enums::Updates>>,
    },
}

impl SyncReply {
    /// Nobody waits any more (the caller gave up).
    fn is_closed(&self) -> bool {
        match self {
            Self::Startup => false,
            Self::Done(reply) => reply.is_closed(),
            Self::Woke { reply, .. } => reply.is_closed(),
            Self::Edited { reply, .. } | Self::NotModified(reply) => reply.is_closed(),
            Self::Answered { reply, .. } => reply.is_closed(),
        }
    }

    /// The server did what was asked; only the difference after it is missing.
    const fn is_done_on_server(&self) -> bool {
        matches!(
            self,
            Self::Edited { .. } | Self::NotModified(_) | Self::Answered { .. }
        )
    }
}

/// A caller waiting for the requests its call started, and for the ones those lead to. Lives as
/// long as the caller waits, at most.
pub(super) struct SyncWaiter {
    lanes: HashSet<UpdatesLane>,
    reply: SyncReply,
}

impl<C: RpcClient + Clone + 'static> SessionActor<C> {
    /// Ends a call to the updates handler that somebody waits for: `reply` goes out when the
    /// requests which that call started are answered, at once if it started none. Follow it with
    /// [`Self::after_updates`].
    pub(super) async fn reply_after_sync(
        &mut self,
        res: std::result::Result<(), ApiError>,
        reply: SyncReply,
    ) {
        let lanes = self.updates.take_touched_lanes();
        match res {
            Ok(()) => self.sync_waiters.push(SyncWaiter { lanes, reply }),
            Err(err) => self.finish_sync(reply, Err(SessionError::Api(err))).await,
        }
    }

    /// Follows every call to the updates handler: hands its events on, applies what was kept if
    /// its difference has arrived, sends the requests it asked for and answers who waited.
    pub(super) async fn after_updates(&mut self) {
        self.drain_update_events().await;
        while self.updates.has_replay() {
            let now_ms = self.now_ms();
            let res = with_shared_session!(self, access => self
                .updates
                .replay_held(&self.rpc, &mut access, now_ms)
                .await);
            if let Err(err) = res {
                warn!(error = %err, "failed to apply an update kept during a difference");
            }
            self.drain_update_events().await;
        }
        let _ = self.updates.take_touched_lanes();
        self.start_updates_requests();
        self.end_startup_sync();
        self.recover_startup();
        self.answer_sync_waiters().await;
        self.persist_updates_state_if_changed();
    }

    /// Sends what the handler asks for, beside the loop. The handler limits how many run.
    fn start_updates_requests(&mut self) {
        for running in self.updates_running.values() {
            if self.logged_out || !self.updates.is_current(&running.id) {
                running.task.abort();
            }
        }
        if self.logged_out {
            return;
        }
        while let Some(request) = self.updates.next_request() {
            let id = request.id().clone();
            let rpc = self.rpc.clone();
            let task = self
                .updates_requests
                .spawn(async move { request.send(&rpc).await });
            self.updates_running
                .insert(task.id(), RunningUpdatesRequest { id, task });
        }
    }

    pub(super) async fn on_updates_request_done(
        &mut self,
        done: std::result::Result<(Id, UpdatesResponse), JoinError>,
    ) {
        let task_id = match &done {
            Ok((id, _)) => *id,
            Err(err) => err.id(),
        };
        let Some(RunningUpdatesRequest { id, .. }) = self.updates_running.remove(&task_id) else {
            return;
        };
        if self.logged_out {
            return;
        }
        self.note_new_sessions_of_startup().await;
        let now_ms = self.now_ms();
        let wanted = self.updates.is_current(&id);
        let res = match done {
            Ok((_, response)) if id.is_startup_catch_up() => {
                // The dialogs bring the unread counts of what arrived while the app was closed.
                let mut access = SharedSession::new(&self.session);
                self.updates
                    .finish_request(&self.rpc, &mut access, response, now_ms)
                    .await
            }
            // Match `Api::Updates::applyDifferenceSlice` -> `History::addNewMessage`
            // (`api/api_updates.cpp`, `history/history.cpp`).
            Ok((_, response)) => with_shared_session!(self, access => self
                .updates
                .finish_request(&self.rpc, &mut access, response, now_ms)
                .await),
            Err(err) => {
                self.updates.abandon_request(&id, now_ms);
                if err.is_cancelled() {
                    Ok(())
                } else {
                    Err(ApiError::ServerError(err.to_string()))
                }
            }
        };
        if let Err(err) = &res {
            warn!(error = %err, lane = ?id.lane(), "updates request failed");
        }
        if wanted {
            self.advance_sync_waiters(id.lane(), res).await;
        }
        self.after_updates().await;
    }

    /// A request of `lane` was answered: who waits for it waits for what it led to as well, or
    /// hears about its failure now (the retry comes by itself later).
    async fn advance_sync_waiters(
        &mut self,
        lane: &UpdatesLane,
        res: std::result::Result<(), ApiError>,
    ) {
        let touched = self.updates.take_touched_lanes();
        match res {
            Ok(()) => {
                for waiter in &mut self.sync_waiters {
                    if waiter.lanes.contains(lane) {
                        waiter.lanes.extend(touched.iter().cloned());
                    }
                }
            }
            Err(err) => {
                let waiters = std::mem::take(&mut self.sync_waiters);
                for waiter in waiters {
                    if waiter.lanes.contains(lane) {
                        self.finish_sync(waiter.reply, Err(SessionError::Api(err.clone())))
                            .await;
                    } else {
                        self.sync_waiters.push(waiter);
                    }
                }
            }
        }
    }

    async fn answer_sync_waiters(&mut self) {
        let waiters = std::mem::take(&mut self.sync_waiters);
        for mut waiter in waiters {
            waiter.lanes.retain(|lane| self.updates.is_lane_busy(lane));
            if self.logged_out && !waiter.reply.is_done_on_server() {
                self.finish_sync(waiter.reply, Err(SessionError::RuntimeClosed))
                    .await;
            } else if self.logged_out || waiter.lanes.is_empty() {
                self.finish_sync(waiter.reply, Ok(())).await;
            } else if !waiter.reply.is_closed() {
                self.sync_waiters.push(waiter);
            }
        }
    }

    /// The runtime ends: what the server has done is reported as done. The others hear that the
    /// runtime is closed when their channel is dropped.
    pub(super) async fn answer_before_shutdown(&mut self) {
        for waiter in std::mem::take(&mut self.sync_waiters) {
            if waiter.reply.is_done_on_server() {
                self.finish_sync(waiter.reply, Ok(())).await;
            }
        }
    }

    async fn finish_sync(&mut self, reply: SyncReply, res: Result<()>) {
        match reply {
            SyncReply::Startup => {
                self.startup_sync_result = Some(res);
                self.finish_startup();
            }
            SyncReply::Done(reply) => {
                let _ = reply.send(res);
            }
            SyncReply::Woke { acted, reply } => {
                let _ = reply.send(res.map(|()| acted));
            }
            SyncReply::Edited { updates, reply } => {
                if let Err(err) = res {
                    warn!(error = %err, "failed to apply the answer of an edit");
                }
                let _ = reply.send(Ok(Some(*updates)));
            }
            SyncReply::NotModified(reply) => {
                if let Err(err) = res {
                    warn!(error = %err, "difference sync after MESSAGE_NOT_MODIFIED failed");
                }
                let _ = reply.send(Ok(None));
            }
            SyncReply::Answered { updates, reply } => {
                if let Err(err) = res {
                    warn!(error = %err, "failed to apply the answer of a queued request");
                }
                let _ = reply.send(Ok(*updates));
            }
        }
    }

    /// The start itself makes one session. Another one while the first difference is on its way
    /// means that the `seq` of its answer is of the session that is gone.
    async fn note_new_sessions_of_startup(&mut self) {
        if !self.startup_sync_running || !self.startup_ran_difference {
            return;
        }
        let Some(rx) = self.new_session_rx.as_mut() else {
            return;
        };
        let before = self.startup_new_sessions;
        loop {
            match rx.try_recv() {
                Ok(dc_id) if dc_id == self.rpc.main_dc_id() => self.startup_new_sessions += 1,
                Ok(_) => {}
                Err(TryRecvError::Lagged(_)) => self.startup_new_sessions += 2,
                Err(TryRecvError::Empty | TryRecvError::Closed) => break,
            }
        }
        if self.startup_new_sessions > before.max(1) {
            let now_ms = self.now_ms();
            let mut access = SharedSession::new(&self.session);
            let res = self
                .updates
                .on_new_session_created(&self.rpc, &mut access, now_ms)
                .await;
            if let Err(err) = res {
                warn!(error = %err, "getDifference on new_session_created failed");
            }
        }
    }

    /// Once the account's first difference is applied, `new_session_created` is listened to: a
    /// notice from before its answer would only repeat it.
    fn end_startup_sync(&mut self) {
        if !self.startup_sync_running || self.updates.is_syncing() {
            return;
        }
        self.startup_sync_running = false;
        if self.startup_ran_difference
            && !self.updates.state_machine().requesting_difference()
            && let Some(rx) = self.new_session_rx.as_mut()
        {
            while rx.try_recv().is_ok() {}
        }
    }

    /// The first sync failed and a later try worked: the startup is over after all.
    fn recover_startup(&mut self) {
        if !self.startup_sync_failed
            || self.updates.is_syncing()
            || self.updates.state_machine().requesting_difference()
        {
            return;
        }
        self.startup_sync_failed = false;
        self.startup_sync_result = Some(Ok(()));
        self.startup_dialogs_result = Some(Ok(()));
        self.finish_startup();
    }

    /// The startup is over when both the updates and the first chats answered.
    pub(super) fn finish_startup(&mut self) {
        if self.startup_sync_result.is_none() || self.startup_dialogs_result.is_none() {
            return;
        }
        let sync = self.startup_sync_result.take().unwrap_or(Ok(()));
        let dialogs = self.startup_dialogs_result.take().unwrap_or(Ok(()));
        self.startup_sync_failed = sync.is_err() && dialogs.is_ok();
        let startup_res = sync.and(dialogs);
        match &startup_res {
            Ok(()) => {
                self.ready.store(true, std::sync::atomic::Ordering::Release);
                self.ready_result = Some(Ok(()));
                let _ = self.session_events_tx.send(SessionEvent::Ready);
                if self.refresh_self_after_startup {
                    let rpc = self.rpc.clone();
                    self.self_refresh = Some(Box::pin(async move {
                        rpc.invoke(&tl_fns::users::GetUsers {
                            id: vec![tl_enums::InputUser::Self_],
                        })
                        .await
                        .map_err(Into::into)
                    }));
                }
            }
            Err(err) => {
                let msg = err.to_string();
                warn!(error = %msg, "session startup sync failed");
                self.ready_result = Some(Err(msg.clone()));
                // A revoked or unregistered key logs out at once instead of reporting a sync
                // error: a client whose `RpcClient` has no auth-failure stream (or whose stream
                // has not been read yet) gets the same logout as `MtprotoRpc`.
                if let Some(rpc) = fatal_auth_error(err) {
                    let event = unauthorized_logout(rpc.name.clone());
                    self.log_out(event);
                } else {
                    let _ = self.session_events_tx.send(SessionEvent::SyncError(msg));
                }
            }
        }
        let cached_err = startup_res.err().map(|err| err.to_string());
        for waiter in self.ready_waiters.drain(..) {
            let _ = waiter.send(match &cached_err {
                None => Ok(()),
                Some(msg) => Err(SessionError::Api(ApiError::ServerError(msg.clone()))),
            });
        }
    }

    /// Tells the app that the account is logged out. The answers still on their way belong to
    /// the login that is gone: they are dropped, and no difference is asked for any more.
    pub(super) fn log_out(&mut self, event: SessionEvent) {
        self.logged_out = true;
        self.updates_requests.abort_all();
        let _ = self.session_events_tx.send(event);
    }
}
