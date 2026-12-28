//! Settings reads answered in the background (TGB-3070).
//!
//! The first time a Settings screen asks for its active sessions, blocked users, account TTL,
//! cloud password state or scope notification defaults, the getter returns the cached value
//! (or a placeholder) at once and the request runs off the UI thread, like tdesktop's
//! `request(...).done(...)`; the views are woken when the answer is stored.
//! [`SettingsBackend::settings_read_pending`](tg_app_core::settings::backend::SettingsBackend)
//! tells the screen to show tdesktop's loading state meanwhile.
//!
//! An answer is stored only while its read is still current: a local change made after the
//! request went out ([`SettingsReads::invalidate`]) or a reset of every settings cache
//! ([`SettingsReads::reset`]) makes it stale, so a late answer never overwrites newer state.
//!
//! A read that failed is not an answer: the screen says so, and it is read again after a pause
//! that gets longer with every failure ([`retry_after`]).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tg_api::convert::apply_tl_users_and_chats;
use tg_tl::{enums as tl_enums, functions as tl_fns};
use tracing::debug;

use crate::chat_helpers::PanelPart;
use crate::convert::{authorization_from_tl, blocked_ref, now_unix_i32};
use crate::list_loads::retry_after;
use crate::session::LiveSession;
use tg_app_core::core_types::drawing_thread;
use tg_app_core::settings::backend::{ActiveSession, PeerRef, PrivacyKey, SettingsRead};

/// The reads in flight and what made their answers stale.
#[derive(Debug, Default)]
pub(crate) struct SettingsReads {
    in_flight: HashSet<SettingsRead>,
    /// Reads answered at least once since the last [`Self::reset`].
    answered: HashSet<SettingsRead>,
    /// Reads that did not come: when the last one ended, and how many in a row.
    failed: HashMap<SettingsRead, (Instant, u32)>,
    generations: HashMap<SettingsRead, u64>,
    epoch: u64,
}

/// One started read; its answer may be stored while [`SettingsReads::is_current`] holds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReadTicket {
    read: SettingsRead,
    generation: (u64, u64),
}

impl SettingsReads {
    fn generation(&self, read: SettingsRead) -> (u64, u64) {
        (
            self.epoch,
            self.generations.get(&read).copied().unwrap_or(0),
        )
    }

    fn ticket(&self, read: SettingsRead) -> ReadTicket {
        ReadTicket {
            read,
            generation: self.generation(read),
        }
    }

    /// Starts `read`, or `None` while it is already on its way or failed a moment ago.
    fn begin(&mut self, read: SettingsRead) -> Option<ReadTicket> {
        let too_early = self
            .failed
            .get(&read)
            .is_some_and(|(when, times)| when.elapsed() < retry_after(*times));
        (!too_early && self.in_flight.insert(read)).then(|| self.ticket(read))
    }

    /// Ends a read. Returns the pause before the next one when it did not come.
    fn finish(&mut self, ticket: ReadTicket, came: bool) -> Option<Duration> {
        self.in_flight.remove(&ticket.read);
        if came {
            self.failed.remove(&ticket.read);
            if self.is_current(ticket) {
                self.answered.insert(ticket.read);
            }
            return None;
        }
        let failed = self
            .failed
            .entry(ticket.read)
            .or_insert((Instant::now(), 0));
        *failed = (Instant::now(), failed.1 + 1);
        Some(retry_after(failed.1))
    }

    /// Whether the answer of `ticket` may still be stored.
    pub(crate) fn is_current(&self, ticket: ReadTicket) -> bool {
        self.generation(ticket.read) == ticket.generation
    }

    /// A local change made answers already on their way for `read` stale; the screen keeps
    /// showing the last value while the next read runs.
    pub(crate) fn invalidate(&mut self, read: SettingsRead) {
        *self.generations.entry(read).or_default() += 1;
    }

    /// The server may have something else than the screen shows: the value counts as unknown until
    /// it was read again, which happens at once.
    pub(crate) fn forget(&mut self, read: SettingsRead) {
        self.invalidate(read);
        self.answered.remove(&read);
        self.failed.remove(&read);
    }

    /// Every settings cache was dropped: answers on their way are stale and each screen shows
    /// its loading state again until its next answer.
    pub(crate) fn reset(&mut self) {
        self.epoch += 1;
        self.answered.clear();
        self.failed.clear();
    }

    /// `true` while `read` has never been answered and is on its way.
    pub(crate) fn pending(&self, read: SettingsRead) -> bool {
        self.in_flight.contains(&read) && !self.answered.contains(&read) && !self.failed(read)
    }

    /// `true` while nothing is known of `read` because it did not come. It stays so while the read
    /// is tried again: a try takes far longer than the pause.
    pub(crate) fn failed(&self, read: SettingsRead) -> bool {
        self.failed.contains_key(&read) && !self.answered.contains(&read)
    }

    /// The next look asks at once.
    #[cfg(test)]
    pub(crate) fn retry_now(&mut self) {
        for (when, _) in self.failed.values_mut() {
            if let Some(long_ago) = when.checked_sub(Duration::from_secs(3600)) {
                *when = long_ago;
            }
        }
    }

    fn is_idle(&self) -> bool {
        self.in_flight.is_empty()
    }
}

/// Ends a read when its loader returns or unwinds, so a read is never stuck "in flight".
struct FinishOnDrop {
    live: LiveSession,
    ticket: ReadTicket,
    came: bool,
}

impl Drop for FinishOnDrop {
    fn drop(&mut self) {
        let mut pause = None;
        if let Ok(mut c) = self.live.cache.lock() {
            pause = c.settings_reads.finish(self.ticket, self.came);
        }
        let bridge = Arc::clone(self.live.bridge_state());
        bridge.mark_views_changed();
        bridge.notify_ui();
        // The window is drawn again when the next try is due, and reads the value.
        if let Some(pause) = pause {
            self.live.runtime.tokio_handle().spawn(async move {
                tokio::time::sleep(pause).await;
                bridge.mark_views_changed();
                bridge.notify_ui();
            });
        }
    }
}

impl LiveSession {
    /// Runs `load` off the UI thread unless `read` is already on its way. `load` stores its
    /// answer only while [`SettingsReads::is_current`] holds for the ticket it gets.
    pub(crate) fn spawn_settings_read(
        &self,
        read: SettingsRead,
        load: impl FnOnce(&Self, ReadTicket) -> Result<(), String> + Send + 'static,
    ) {
        let Some(ticket) = self
            .cache
            .lock()
            .ok()
            .and_then(|mut c| c.settings_reads.begin(read))
        else {
            return;
        };
        let live = self.clone();
        // The loaders reuse the blocking request helpers, so they run on the blocking pool.
        drop(self.runtime.tokio_handle().spawn_blocking(move || {
            let mut guard = FinishOnDrop {
                live,
                ticket,
                came: false,
            };
            match load(&guard.live, ticket) {
                Ok(()) => guard.came = true,
                Err(error) => debug!(?read, %error, "a setting was not read"),
            }
        }));
    }

    /// Reads a setting that is not known: a thread that draws gets it later, one that may wait
    /// has it when this returns.
    pub(crate) fn read_setting(
        &self,
        read: SettingsRead,
        load: impl FnOnce(&Self, ReadTicket) -> Result<(), String> + Send + 'static,
    ) {
        if crate::box_work::may_wait() {
            self.read_setting_now(read, load);
        } else {
            self.spawn_settings_read(read, load);
        }
    }

    /// Reads a setting and waits for it.
    pub(crate) fn read_setting_now(
        &self,
        read: SettingsRead,
        load: impl FnOnce(&Self, ReadTicket) -> Result<(), String>,
    ) {
        let Ok(ticket) = self.cache.lock().map(|c| c.settings_reads.ticket(read)) else {
            return;
        };
        let came = load(self, ticket).is_ok();
        if let Ok(mut c) = self.cache.lock() {
            // Another read of the same setting can be on its way: it ends by itself.
            let in_flight = c.settings_reads.in_flight.contains(&read);
            let _ = c.settings_reads.finish(ticket, came);
            if in_flight {
                c.settings_reads.in_flight.insert(read);
            }
        }
    }

    /// The next look at `reads` asks the server again; until its answer the last values stay. What
    /// is on its way, or was changed here and is not sent yet, is new enough.
    pub(crate) fn read_again(&self, reads: &[SettingsRead]) {
        if !self.ui_rpc.is_idle() {
            return;
        }
        let Ok(mut c) = self.cache.lock() else {
            return;
        };
        for &read in reads {
            if !c.settings_reads.in_flight.contains(&read) {
                c.unread(read);
            }
        }
        drop(c);
        if reads.contains(&SettingsRead::Websites) {
            crate::settings_extra::unread_websites(self);
        }
    }

    /// Something of the settings was changed on another device: a page that shows it asks again.
    pub fn settings_changed_elsewhere(&self, event: &tg_session::SessionEvent) {
        use tg_session::SessionEvent as E;
        match event {
            E::PrivacyChanged => {
                self.read_again(&PrivacyKey::ALL.map(SettingsRead::Privacy));
            }
            E::NewAuthorization(_) => self.read_again(&[SettingsRead::ActiveSessions]),
            // `ApiWrap::updateStickers` after `lastStickersUpdate = 0` (`api/api_updates.cpp`).
            E::StickerSets { emojis: true, .. }
            | E::StickerSetsOrder { emojis: true, .. }
            | E::MoveStickerSetToTop { emojis: true, .. } => {
                self.panel_changed_elsewhere(PanelPart::EmojiSets);
            }
            E::StickerSets { .. }
            | E::StickerSetsOrder { .. }
            | E::MoveStickerSetToTop { .. }
            | E::RecentStickers
            | E::FavedStickers => self.panel_changed_elsewhere(PanelPart::Stickers),
            E::NewStickerSet(_) => {
                self.panel_changed_elsewhere(PanelPart::Stickers);
                self.panel_changed_elsewhere(PanelPart::EmojiSets);
            }
            E::ReadFeaturedStickers => self.panel_changed_elsewhere(PanelPart::Featured),
            E::SavedGifs => self.panel_changed_elsewhere(PanelPart::Gifs),
            _ => {}
        }
    }

    /// `read` is asked for again once everything that is queued now was sent: an answer from before
    /// a later change would undo it on screen.
    pub(crate) fn unread_after_queue(&self, read: SettingsRead) {
        let live = self.clone();
        self.ui_rpc.push(async move {
            if let Ok(mut c) = live.cache.lock() {
                c.settings_reads.invalidate(read);
                c.unread(read);
            }
            live.bridge_state().notify_ui();
        });
    }

    /// `true` while nothing is known of `read` because it did not come.
    pub(crate) fn settings_read_failed_now(&self, read: SettingsRead) -> bool {
        self.cache
            .lock()
            .is_ok_and(|c| c.settings_reads.failed(read))
    }

    /// `true` while `read` has never been answered and is on its way.
    pub(crate) fn settings_read_pending_now(&self, read: SettingsRead) -> bool {
        self.cache
            .lock()
            .is_ok_and(|c| c.settings_reads.pending(read))
    }

    /// Waits for `read` when it is on its way, not longer than `limit`.
    pub(crate) fn wait_settings_read(&self, read: SettingsRead, limit: Duration) {
        let started = Instant::now();
        if self
            .cache
            .lock()
            .is_ok_and(|c| c.settings_reads.in_flight.contains(&read))
        {
            drawing_thread::waits_for("settings_reads::wait_settings_read");
        }
        while started.elapsed() < limit
            && self
                .cache
                .lock()
                .is_ok_and(|c| c.settings_reads.in_flight.contains(&read))
        {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Waits until every Settings read started so far has been answered. Returns `false` after
    /// `limit`. For tests only.
    #[doc(hidden)]
    pub fn wait_settings_reads(&self, limit: Duration) -> bool {
        let started = Instant::now();
        loop {
            if self.cache.lock().is_ok_and(|c| c.settings_reads.is_idle()) {
                return true;
            }
            if started.elapsed() >= limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// `account.getAuthorizations` (`Api::Authorizations::reload`).
    pub(crate) fn load_active_sessions(&self, ticket: ReadTicket) -> Result<(), String> {
        let tl_enums::account::Authorizations::Authorizations(resp) =
            self.invoke_rpc(tl_fns::account::GetAuthorizations {})?;
        if let Ok(mut c) = self.cache.lock()
            && c.settings_reads.is_current(ticket)
        {
            c.sessions_loaded = true;
            c.active_sessions = resp
                .authorizations
                .iter()
                .map(|a| {
                    let tl_enums::Authorization::Authorization(inner) = a;
                    authorization_from_tl(inner)
                })
                .collect::<Vec<ActiveSession>>();
            if resp.authorization_ttl_days > 0 {
                c.session_ttl_days = resp.authorization_ttl_days;
            }
        }
        Ok(())
    }

    /// `users.getFullUser` of the account itself (`UserData::updateFull`): the only place where the
    /// server tells its bio and birthday.
    pub(crate) fn load_own_profile(&self, ticket: ReadTicket) -> Result<(), String> {
        let id = tl_enums::InputUser::Self_;
        let tl_enums::users::UserFull::UserFull(full) =
            self.invoke_rpc(tl_fns::users::GetFullUser { id })?;
        if !self
            .cache
            .lock()
            .is_ok_and(|c| c.settings_reads.is_current(ticket))
        {
            return Ok(());
        }
        self.write_session(|s| {
            apply_tl_users_and_chats(s, &full.users, &full.chats);
            tg_api::convert::apply_tl_user_full(s, &full.full_user);
        });
        let tl_enums::UserFull::UserFull(own) = &full.full_user;
        if let Ok(mut c) = self.cache.lock() {
            c.own_profile_loaded = true;
            c.public_photo = own.fallback_photo.is_some();
        }
        Ok(())
    }

    /// `account.getAccountTTL` (`Api::SelfDestruct::reload`).
    pub(crate) fn load_account_ttl(&self, ticket: ReadTicket) -> Result<(), String> {
        let tl_enums::AccountDaysTTL::AccountDaysTTL(ttl) =
            self.invoke_rpc(tl_fns::account::GetAccountTTL {})?;
        let days = ttl.days;
        if let Ok(mut c) = self.cache.lock()
            && c.settings_reads.is_current(ticket)
            && !c.account_ttl_loaded
        {
            c.account_ttl_loaded = true;
            c.account_ttl_days = days;
        }
        Ok(())
    }

    /// `contacts.getBlocked` (`Api::BlockedPeers::reload`).
    pub(crate) fn load_blocked_users(&self, ticket: ReadTicket) -> Result<(), String> {
        const PART: i32 = 100;
        let now = now_unix_i32();
        let mut list: Vec<PeerRef> = Vec::new();
        let mut offset = 0;
        loop {
            let req = tl_fns::contacts::GetBlocked {
                my_stories_from: false,
                offset,
                limit: PART,
            };
            let (blocked, users, chats, total) = match self.invoke_rpc(req)? {
                tl_enums::contacts::Blocked::Blocked(b) => (b.blocked, b.users, b.chats, 0),
                tl_enums::contacts::Blocked::Slice(b) => (b.blocked, b.users, b.chats, b.count),
            };
            offset += i32::try_from(blocked.len()).unwrap_or(PART);
            let is_last = blocked.is_empty() || offset >= total;
            self.write_session(|s| {
                apply_tl_users_and_chats(s, &users, &chats);
                for tl_enums::PeerBlocked::PeerBlocked(inner) in &blocked {
                    let id = tg_api::convert::peer_id_from_tl(&inner.peer_id);
                    s.set_peer_blocked(id, true);
                    // Somebody blocked between two parts moves the others.
                    if let Some(peer) = s.peer(id).filter(|_| list.iter().all(|p| p.id != id.0)) {
                        list.push(blocked_ref(peer, now));
                    }
                }
            });
            if is_last {
                break;
            }
        }
        if let Ok(mut c) = self.cache.lock()
            && c.settings_reads.is_current(ticket)
        {
            c.blocked_loaded = true;
            c.blocked_peers = list;
        }
        Ok(())
    }

    /// `account.getPassword` (`Core::CloudPasswordState` reload). While it does not come the
    /// screen does not say that there is no password.
    pub(crate) fn load_cloud_password(&self, ticket: ReadTicket) -> Result<(), String> {
        let tl_enums::account::Password::Password(pwd) =
            self.invoke_rpc(tl_fns::account::GetPassword {})?;
        let state = crate::admin::cloud_password_state_from_tl(&pwd);
        if let Ok(mut c) = self.cache.lock()
            && c.settings_reads.is_current(ticket)
            && !c.cloud_password_loaded
        {
            c.cloud_password_loaded = true;
            c.cloud_password = state;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_is_pending_until_its_first_answer() {
        let mut reads = SettingsReads::default();
        let read = SettingsRead::AccountTtl;
        let ticket = reads.begin(read).expect("first start");
        assert!(reads.begin(read).is_none(), "one request at a time");
        assert!(reads.pending(read));
        assert_eq!(reads.finish(ticket, true), None);
        assert!(!reads.pending(read));
        assert!(reads.is_idle());

        // A reload after a local change keeps showing the last value.
        reads.invalidate(read);
        let again = reads.begin(read).expect("second start");
        assert!(!reads.pending(read));
        reads.finish(again, true);
    }

    #[test]
    fn a_read_that_failed_says_so_until_it_came_and_is_tried_less_and_less() {
        let mut reads = SettingsReads::default();
        let read = SettingsRead::CloudPassword;
        for pause in [2, 4, 8] {
            let ticket = reads.begin(read).expect("start");
            assert_eq!(reads.pending(read), pause == 2, "first try only");
            assert_eq!(
                reads.finish(ticket, false),
                Some(Duration::from_secs(pause))
            );
            assert!(reads.failed(read) && !reads.pending(read));
            assert!(reads.begin(read).is_none(), "not at once");
            reads.retry_now();
        }
        let ticket = reads.begin(read).expect("start");
        reads.finish(ticket, true);
        assert!(!reads.failed(read));

        // A value that is known stays when it does not come again, but not a forgotten one.
        let ticket = reads.begin(read).expect("start");
        reads.finish(ticket, false);
        assert!(!reads.failed(read));
        reads.forget(read);
        let ticket = reads.begin(read).expect("at once");
        assert!(reads.pending(read));
        reads.finish(ticket, false);
        assert!(reads.failed(read));
    }

    #[test]
    fn a_change_made_after_the_request_makes_its_answer_stale() {
        let mut reads = SettingsReads::default();
        let read = SettingsRead::BlockedUsers;
        let ticket = reads.begin(read).expect("start");
        reads.invalidate(read);
        assert!(!reads.is_current(ticket));
        reads.finish(ticket, true);
        assert!(reads.is_idle());
        assert!(!reads.answered.contains(&read));

        let other = reads.begin(SettingsRead::CloudPassword).expect("start");
        reads.reset();
        assert!(!reads.is_current(other));
    }
}
