//! The settings of a group or channel that are saved with one click, outside of "Save"
//! (`Controller::saveForum`, `saveSignatures` and the like of `edit_peer_info_box.cpp`): the new
//! state shows at once, the server is asked in the background, and a refusal puts the old state
//! back and is told.
//!
//! Clicks on one switch end in the state of the last one. A click that was not sent yet when the
//! next one comes is not sent at all.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tg_app_core::user_error::{self, UserFacingError};

use crate::boxes::edit_peer::EditPeerInfoBoxState;
use crate::boxes::waits::{SwitchEnd, SwitchWork};
use crate::boxes::{BoxEvent, BoxKind};
use crate::info::backend::InfoBackend;

/// A switch and what it is set to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Switch {
    /// Topics, and whether they are shown as tabs.
    Forum {
        on: bool,
        tabs: bool,
        /// A discussion group cannot have topics.
        linked: bool,
    },
    ViewAsMessages(bool),
    MembersHidden(bool),
    Boosts(u32),
    AutoTranslation(bool),
    /// Direct messages to a channel, and what a message costs.
    PaidMessages {
        direct: bool,
        stars: i64,
    },
    AntiSpam {
        on: bool,
        /// Members of the group: a small one cannot have it.
        members: u32,
    },
}

impl Switch {
    fn is_same_as(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

#[derive(Debug, Clone)]
struct Waiting {
    number: u64,
    /// What the server has.
    before: Switch,
    after: Switch,
    /// Set by whoever comes first: the work that sends it, or the next click that replaces it.
    taken: Arc<AtomicBool>,
}

/// The clicks the server has not answered.
#[derive(Default)]
pub(super) struct Switches {
    waiting: Vec<Waiting>,
    last_number: u64,
    work: Vec<SwitchWork>,
}

/// A copy of the box has nothing to send; what is waited for is known to it.
impl Clone for Switches {
    fn clone(&self) -> Self {
        Self {
            waiting: self.waiting.clone(),
            last_number: self.last_number,
            work: Vec::new(),
        }
    }
}

impl std::fmt::Debug for Switches {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Switches").field(&self.waiting).finish()
    }
}

impl EditPeerInfoBoxState {
    /// What is shown for the switch `like` is about.
    const fn shown(&self, like: Switch) -> Switch {
        match like {
            Switch::Forum { linked, .. } => Switch::Forum {
                on: self.mgmt.is_forum,
                tabs: self.mgmt.forum_tabs,
                linked,
            },
            Switch::ViewAsMessages(_) => Switch::ViewAsMessages(self.mgmt.view_forum_as_messages),
            Switch::MembersHidden(_) => Switch::MembersHidden(self.mgmt.participants_hidden),
            Switch::Boosts(_) => Switch::Boosts(self.mgmt.boosts_unrestrict),
            Switch::AutoTranslation(_) => Switch::AutoTranslation(self.mgmt.autotranslation),
            Switch::PaidMessages { .. } => Switch::PaidMessages {
                direct: self.mgmt.broadcast_messages_allowed,
                stars: self.mgmt.stars_per_message,
            },
            Switch::AntiSpam { members, .. } => Switch::AntiSpam {
                on: self.anti_spam_enabled,
                members,
            },
        }
    }

    fn show(&mut self, switch: Switch) {
        match switch {
            Switch::Forum { on, tabs, .. } => {
                self.mgmt.is_forum = on;
                self.mgmt.forum_tabs = on && tabs;
            }
            Switch::ViewAsMessages(on) => self.mgmt.view_forum_as_messages = on,
            Switch::MembersHidden(on) => self.mgmt.participants_hidden = on,
            Switch::Boosts(boosts) => self.mgmt.boosts_unrestrict = boosts,
            Switch::AutoTranslation(on) => self.mgmt.autotranslation = on,
            Switch::PaidMessages { direct, stars } => {
                self.mgmt.broadcast_messages_allowed = direct;
                self.mgmt.stars_per_message = stars;
            }
            Switch::AntiSpam { on, .. } => self.anti_spam_enabled = on,
        }
    }

    /// Asks the server for `switch` and waits for it.
    fn save_switch(&mut self, switch: Switch, backend: &mut dyn InfoBackend) -> Result<(), String> {
        match switch {
            Switch::Forum { on, tabs, linked } => self.try_toggle_forum(on, tabs, linked, backend),
            Switch::ViewAsMessages(on) => self.try_toggle_view_as_messages(on, backend),
            Switch::MembersHidden(on) => self.try_toggle_participants_hidden(on, backend),
            Switch::Boosts(boosts) => self.try_set_boosts_unrestrict(boosts, backend),
            Switch::AutoTranslation(on) => self.try_toggle_autotranslation(on, backend),
            Switch::PaidMessages { direct, stars } => {
                self.try_apply_paid_messages_price(direct, stars, backend)
            }
            Switch::AntiSpam { on, members } => self.try_toggle_anti_spam(on, members, backend),
        }
    }

    /// Shows `switch` and hands the work to the host of the box.
    pub(super) fn click_switch(&mut self, switch: Switch) {
        let before = self.shown(switch);
        self.show(switch);
        self.mgmt_notice = None;
        self.anti_spam_notice = None;
        // The state of this box, for the checks that are made before the server is asked.
        let mut copy = self.clone();
        let peer_id = self.peer_id;
        let taken = Arc::new(AtomicBool::new(false));
        let switches = self.switches_mut();
        // A click that is still in the queue is not sent any more: this one goes back to what that
        // one would have gone back to.
        let replaced = switches
            .waiting
            .iter()
            .position(|w| w.after.is_same_as(&switch) && !w.taken.swap(true, Ordering::AcqRel));
        let before = replaced.map_or(before, |at| switches.waiting.remove(at).before);
        switches.last_number += 1;
        let number = switches.last_number;
        switches.waiting.push(Waiting {
            number,
            before,
            after: switch,
            taken: Arc::clone(&taken),
        });
        switches.work.push(Box::new(move |backend| -> SwitchEnd {
            if taken.swap(true, Ordering::AcqRel) {
                return Box::new(|_| Vec::new());
            }
            let answer = copy.save_switch(switch, backend);
            Box::new(move |kind| match (kind, answer) {
                (Some(BoxKind::EditPeerInfo(state)), answer) => state.settle(number, answer),
                (_, Err(raw)) => vec![BoxEvent::Refused(user_error::group_setting(&raw))],
                (_, Ok(())) => vec![BoxEvent::PeerUpdated(peer_id)],
            })
        }));
    }

    /// The server answered the click `number`.
    fn settle(&mut self, number: u64, answer: Result<(), String>) -> Vec<BoxEvent> {
        let waiting = &mut self.switches_mut().waiting;
        let Some(at) = waiting.iter().position(|w| w.number == number) else {
            return Vec::new();
        };
        let done = waiting.remove(at);
        let next = waiting.iter_mut().find(|w| w.after.is_same_as(&done.after));
        let clicked_again = next.is_some();
        if let Some(next) = next {
            next.before = if answer.is_ok() {
                done.after
            } else {
                done.before
            };
        }
        match answer {
            Ok(()) => vec![BoxEvent::PeerUpdated(self.peer_id)],
            // The later click has its own answer.
            Err(_) if clicked_again => Vec::new(),
            Err(raw) => {
                self.show(done.before);
                let error = user_error::group_setting(&raw);
                self.note(&done.after, &error);
                vec![BoxEvent::Refused(error)]
            }
        }
    }

    fn note(&mut self, switch: &Switch, error: &UserFacingError) {
        let text = error.clone().into_text();
        if matches!(switch, Switch::AntiSpam { .. }) {
            self.anti_spam_notice = text;
        } else {
            self.mgmt_notice = text;
        }
    }

    /// This box comes back from being saved. `shown` was on screen meanwhile and got the answers
    /// about the switches that were on their way.
    pub(super) fn keep_switches_of(&mut self, shown: Self) {
        self.mgmt = shown.mgmt;
        self.mgmt_notice = shown.mgmt_notice;
        self.anti_spam_enabled = shown.anti_spam_enabled;
        self.anti_spam_notice = shown.anti_spam_notice;
        *self.switches_mut() = shown.switches;
    }

    /// The state was read again: what was clicked and not answered stays on screen.
    pub(super) fn show_waiting_switches(&mut self) {
        let waiting: Vec<_> = self
            .switches_mut()
            .waiting
            .iter()
            .map(|w| w.after)
            .collect();
        for switch in waiting {
            self.show(switch);
        }
    }

    /// What was clicked since the last call, for the server.
    pub(super) fn take_switches(&mut self) -> Vec<SwitchWork> {
        std::mem::take(&mut self.switches_mut().work)
    }
}
