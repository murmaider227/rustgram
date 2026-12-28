//! Stars under a post (`Data::Reactions::schedulePaid`, `Payments::TryAddingPaidReaction`).
//!
//! A click counts at once and is sent only when the time to undo it is over; clicks until then are
//! one payment.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::chat_helpers::backend::PaidReactionPrivacy;
use crate::history::backend::ReactionCounter;
use crate::stand_in::types::{MsgId, PeerId};

/// `kPaidAccumulatePeriod`.
pub const PAID_DELAY: Duration = Duration::from_millis(5_500);
/// The note goes this much before the request (`total % 1000` in `PaidReactionToast::maybeShowFor`).
const NOTE_ENDS_BEFORE: Duration = Duration::from_millis(500);
/// `kMaxTopPaidShown`.
pub const MAX_TOP_SENDERS: usize = 3;

/// A post: its chat and its number there.
pub type Post = (PeerId, MsgId);

/// Stars for one post that are not sent yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingStars {
    /// The post.
    pub post: Post,
    /// How many; 0 changes only who is seen as the sender.
    pub stars: i32,
    /// As whom, when that was chosen.
    pub shown: Option<PaidReactionPrivacy>,
    /// The name that was chosen without Stars: it stays when the Stars are taken back.
    pub renamed: Option<PaidReactionPrivacy>,
    /// When they are sent.
    pub send_at: Instant,
}

/// Stars that can still be taken back. The post clicked last is at the end.
#[derive(Debug, Clone)]
pub struct PaidQueue {
    waiting: Vec<WaitingStars>,
    delay: Duration,
}

impl Default for PaidQueue {
    fn default() -> Self {
        Self::with_delay(PAID_DELAY)
    }
}

impl PaidQueue {
    /// A queue that waits `delay` after the last click.
    #[must_use]
    pub const fn with_delay(delay: Duration) -> Self {
        Self {
            waiting: Vec::new(),
            delay,
        }
    }

    /// `MessageReactions::scheduleSendPaid`: the time begins again with every click.
    pub fn add(
        &mut self,
        post: Post,
        stars: i32,
        shown: Option<PaidReactionPrivacy>,
        now: Instant,
    ) {
        let before = self.take(post);
        let before = before.map(|b| (b.stars, b.shown, b.renamed));
        let (stars_before, shown_before, renamed) = before.unwrap_or_default();
        self.waiting.push(WaitingStars {
            post,
            stars: stars_before.saturating_add(stars.max(0)),
            shown: shown.or(shown_before),
            renamed: if stars > 0 {
                renamed
            } else {
                shown.or(renamed)
            },
            send_at: now + self.delay,
        });
    }

    /// Takes the Stars for `post` back and returns how many (`undoScheduledPaid`). A name that was
    /// chosen without them is still sent.
    pub fn undo(&mut self, post: Post) -> i32 {
        let Some(at) = self.waiting.iter().position(|w| w.post == post) else {
            return 0;
        };
        let waiting = &mut self.waiting[at];
        let stars = std::mem::take(&mut waiting.stars);
        waiting.shown = waiting.renamed;
        if waiting.renamed.is_none() {
            self.waiting.remove(at);
        }
        stars
    }

    /// The name for `post` is sent by another request now: Stars that wait get it too.
    pub fn renamed_elsewhere(&mut self, post: Post, shown: PaidReactionPrivacy) {
        for waiting in self.waiting.iter_mut().filter(|w| w.post == post) {
            waiting.shown = Some(shown);
            waiting.renamed = None;
        }
        self.waiting.retain(|w| w.post != post || w.stars > 0);
    }

    /// Everything that waits; nothing does after that.
    pub fn take_all(&mut self) -> Vec<WaitingStars> {
        std::mem::take(&mut self.waiting)
    }

    /// Takes out what waits for `post`.
    fn take(&mut self, post: Post) -> Option<WaitingStars> {
        let at = self.waiting.iter().position(|w| w.post == post)?;
        Some(self.waiting.remove(at))
    }

    /// The first payment whose time has come.
    pub fn take_due(&mut self, now: Instant) -> Option<WaitingStars> {
        let first = self.waiting.iter().min_by_key(|w| w.send_at)?;
        (first.send_at <= now)
            .then_some(first.post)
            .and_then(|post| self.take(post))
    }

    /// When the next one is due.
    #[must_use]
    pub fn next_due(&self) -> Option<Instant> {
        self.waiting.iter().map(|w| w.send_at).min()
    }

    /// Everything is sent now: the program closes (`Reactions::isQuitPrevent`).
    pub fn hurry(&mut self, now: Instant) {
        for waiting in &mut self.waiting {
            waiting.send_at = waiting.send_at.min(now);
        }
    }

    /// What waits for `post`.
    #[must_use]
    pub fn get(&self, post: Post) -> Option<&WaitingStars> {
        self.waiting.iter().find(|w| w.post == post)
    }

    /// The payment that can be undone, the last one first, with the time that is left for it.
    #[must_use]
    pub fn note(&self, now: Instant) -> Option<(&WaitingStars, Duration)> {
        let until = |w: &WaitingStars| w.send_at.checked_sub(NOTE_ENDS_BEFORE.min(self.delay / 5));
        self.waiting.iter().rev().find_map(|waiting| {
            let left = until(waiting)?.saturating_duration_since(now);
            (waiting.stars > 0 && !left.is_zero()).then_some((waiting, left))
        })
    }

    /// The time between the last click and the request.
    #[must_use]
    pub const fn delay(&self) -> Duration {
        self.delay
    }
}

/// The note after a click (`HistoryView::PaidReactionToast`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaidNote {
    /// The post "Undo" is about.
    pub post: Post,
    /// All Stars that are not sent yet.
    pub stars: i32,
    /// They are sent without a name.
    pub anonymous: bool,
    /// The time left to undo.
    pub left: Duration,
    /// The time there is after a click.
    pub total: Duration,
}

/// What became of a click.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaidClick {
    /// The Stars are on the post; they are sent when they are not undone.
    Added,
    /// The balance is asked for: the same click has to be tried again.
    Asking,
    /// The balance has not so many (`SmallBalanceBox`).
    TooFew {
        /// How many Stars are missing.
        missing: i64,
        /// The channel they are for.
        channel: String,
    },
    /// Nothing was added.
    Refused(String),
}

/// One of the top senders (`Ui::PaidReactionTop`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaidSender {
    /// `None`: anonymous.
    pub peer: Option<PeerId>,
    /// A short name; empty for an anonymous one.
    pub name: String,
    /// Stars so far.
    pub stars: i32,
    /// `Some`: this account, when it is seen so. There is one for each way to be seen.
    pub mine: Option<PaidReactionPrivacy>,
}

/// What the box of a post shows (`Payments::ShowPaidReactionDetails`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaidBoxInfo {
    /// The channel that gets the Stars.
    pub channel: String,
    /// The most Stars of one payment (`stars_paid_reaction_amount_max`).
    pub max: i32,
    /// The balance; `None` while it is not known.
    pub balance: Option<i64>,
    /// As whom Stars would be seen now; `None` while nobody knows.
    pub shown: Option<PaidReactionPrivacy>,
    /// Senders with their Stars, the most first. The own entries come in the order they are to be
    /// preferred.
    pub senders: Vec<PaidSender>,
}

impl PaidBoxInfo {
    /// Puts the senders together: `known` from the server with the local Stars, then each way of
    /// `ways` this account can be seen that is not there yet, the current one first.
    #[must_use]
    pub fn senders_of(mut known: Vec<PaidSender>, ways: Vec<PaidSender>) -> Vec<PaidSender> {
        let mine = known
            .iter()
            .find(|s| s.mine.is_some())
            .map_or(0, |s| s.stars);
        for mut way in ways {
            if !known.iter().any(|s| s.mine.is_some() && s.peer == way.peer) {
                way.stars = mine;
                known.push(way);
            }
        }
        known.sort_by_key(|sender| std::cmp::Reverse(sender.stars));
        known
    }

    /// The first three, with `more` Stars from this account seen as `shown` (`FillTopReactors`).
    #[must_use]
    pub fn top(&self, shown: PaidReactionPrivacy, more: i32) -> Vec<PaidSender> {
        let seen = self
            .senders
            .iter()
            .filter(|s| s.mine.is_none_or(|as_whom| as_whom == shown));
        let mut top: Vec<PaidSender> = seen.cloned().collect();
        for sender in &mut top {
            if sender.mine.is_some() {
                sender.stars = sender.stars.saturating_add(more);
            }
        }
        top.sort_by_key(|sender| std::cmp::Reverse(sender.stars));
        top.retain(|sender| sender.stars > 0);
        top.truncate(MAX_TOP_SENDERS);
        top
    }
}

/// Stars under posts. Nothing here waits for the server.
pub trait PaidReactionsBackend {
    /// `Payments::TryAddingPaidReaction`: puts `stars` more on the post, seen as `shown` when that
    /// was chosen. With 0 Stars only that changes.
    fn add_paid_reaction(
        &mut self,
        post: Post,
        stars: i32,
        shown: Option<PaidReactionPrivacy>,
    ) -> PaidClick;

    /// Takes back all Stars of the post that are not sent yet; a name chosen without them stays.
    fn undo_paid_reaction(&mut self, post: Post);

    /// What can be undone now.
    fn paid_note(&self) -> Option<PaidNote>;

    /// As whom Stars for the post are seen, the same for the note, the box, the list of reactions
    /// and the request; `None` while nobody knows.
    fn paid_shown(&self, post: Post) -> Option<PaidReactionPrivacy>;

    /// The box of a post; `None` when the post is gone or takes no Stars.
    fn paid_box(&self, post: Post) -> Option<PaidBoxInfo>;
}

/// Stars of the demo: they are gone from its balance and nobody gets them.
#[derive(Debug, Clone)]
pub struct DemoStars {
    /// Clicks that can be undone.
    pub queue: PaidQueue,
    /// `None`: it is still asked for.
    pub balance: Option<i64>,
    /// As whom they are seen.
    pub shown: PaidReactionPrivacy,
    /// The own Stars by post.
    mine: HashMap<Post, i32>,
    /// What others sent, for every post.
    pub others: Vec<PaidSender>,
    /// Channels of this account.
    pub channels: Vec<(PeerId, String)>,
}

impl Default for DemoStars {
    fn default() -> Self {
        let other = |id, name: &str, stars| PaidSender {
            peer: Some(PeerId::from_user(id)),
            name: name.to_owned(),
            stars,
            mine: None,
        };
        Self {
            queue: PaidQueue::default(),
            balance: Some(1_250),
            shown: PaidReactionPrivacy::Default,
            mine: HashMap::new(),
            others: vec![other(1_001, "Sam", 120), other(1_002, "Jordan", 45)],
            channels: vec![(PeerId::from_channel(3_002), "Release Notes".to_owned())],
        }
    }
}

impl DemoStars {
    /// [`PaidReactionsBackend::add_paid_reaction`] for a post of `channel`.
    pub fn add(
        &mut self,
        post: Post,
        stars: i32,
        shown: Option<PaidReactionPrivacy>,
        channel: &str,
    ) -> PaidClick {
        while self.queue.take_due(Instant::now()).is_some() {}
        let Some(balance) = self.balance else {
            return PaidClick::Asking;
        };
        let left = balance - i64::from(stars);
        if left < 0 {
            return PaidClick::TooFew {
                missing: -left,
                channel: channel.to_owned(),
            };
        }
        self.balance = Some(left);
        self.shown = shown.unwrap_or(self.shown);
        *self.mine.entry(post).or_default() += stars;
        self.queue.add(post, stars, shown, Instant::now());
        PaidClick::Added
    }

    /// How many Stars came back.
    pub fn undo(&mut self, post: Post) -> i32 {
        let stars = self.queue.undo(post);
        self.balance = self.balance.map(|balance| balance + i64::from(stars));
        *self.mine.entry(post).or_default() -= stars;
        stars
    }

    /// [`PaidReactionsBackend::paid_note`].
    #[must_use]
    pub fn note(&self) -> Option<PaidNote> {
        let (waiting, left) = self.queue.note(Instant::now())?;
        Some(PaidNote {
            post: waiting.post,
            stars: waiting.stars,
            anonymous: self.shown == PaidReactionPrivacy::Anonymous,
            left,
            total: self.queue.delay(),
        })
    }

    /// [`PaidReactionsBackend::paid_box`] for a post of `channel`.
    #[must_use]
    pub fn info(&self, post: Post, channel: &str, me: (PeerId, String)) -> PaidBoxInfo {
        let way = |shown, stars| {
            let (peer, name) = match shown {
                PaidReactionPrivacy::Default => (Some(me.0), me.1.clone()),
                PaidReactionPrivacy::Anonymous => (None, String::new()),
                PaidReactionPrivacy::Peer(peer) => {
                    let known = self.channels.iter().find(|(id, _)| *id == peer);
                    (
                        Some(peer),
                        known.map_or(String::new(), |(_, name)| name.clone()),
                    )
                }
            };
            PaidSender {
                peer,
                name,
                stars,
                mine: Some(shown),
            }
        };
        let mut known = self.others.clone();
        let mine = self.mine.get(&post).copied().unwrap_or(0);
        if mine > 0 {
            known.push(way(self.shown, mine));
        }
        let channels = self
            .channels
            .iter()
            .map(|(id, _)| PaidReactionPrivacy::Peer(*id));
        let own = [
            self.shown,
            PaidReactionPrivacy::Default,
            PaidReactionPrivacy::Anonymous,
        ];
        let ways = own.into_iter().chain(channels).map(|shown| way(shown, 0));
        PaidBoxInfo {
            channel: channel.to_owned(),
            max: 10_000,
            balance: self.balance,
            shown: Some(self.shown),
            senders: PaidBoxInfo::senders_of(known, ways.collect()),
        }
    }

    /// Puts `stars` more on the star among `reactions`, or takes them away.
    pub fn count(reactions: &mut Vec<ReactionCounter>, stars: i32) {
        if !reactions.iter().any(|r| r.emoji == "⭐") {
            let star = ReactionCounter {
                emoji: "⭐".to_owned(),
                count: 0,
                chosen: false,
            };
            reactions.insert(0, star);
        }
        for star in reactions.iter_mut().filter(|r| r.emoji == "⭐") {
            star.count = star.count.saturating_add_signed(stars);
            star.chosen = stars > 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POST: Post = (PeerId(-5), MsgId(7));
    const OTHER: Post = (PeerId(-5), MsgId(8));

    #[test]
    fn clicks_are_one_payment_and_begin_the_time_again() {
        let mut queue = PaidQueue::default();
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        queue.add(POST, 1, None, start);
        queue.add(POST, 1, Some(PaidReactionPrivacy::Anonymous), after(4_000));
        queue.add(POST, 1, None, after(5_000));
        assert_eq!(queue.take_due(after(5_600)), None, "the time began again");
        let (waiting, left) = queue.note(after(5_000)).expect("note");
        assert_eq!((waiting.stars, left), (3, Duration::from_secs(5)));
        assert!(queue.note(after(10_000)).is_none(), "before it is sent");
        let due = queue.take_due(after(10_500)).expect("due");
        assert_eq!(due.stars, 3);
        assert_eq!(due.shown, Some(PaidReactionPrivacy::Anonymous));
        assert_eq!(queue.next_due(), None);
    }

    #[test]
    fn undo_is_about_one_post_and_the_note_goes_back_to_the_other() {
        let mut queue = PaidQueue::default();
        let now = Instant::now();
        queue.add(OTHER, 5, None, now);
        queue.add(POST, 2, None, now);
        assert_eq!(queue.note(now).map(|(w, _)| w.post), Some(POST));
        assert_eq!(queue.undo(POST), 2);
        assert_eq!(
            queue.note(now).map(|(w, _)| (w.post, w.stars)),
            Some((OTHER, 5))
        );
        queue.hurry(now);
        assert_eq!(queue.take_due(now).map(|w| w.post), Some(OTHER));
    }

    #[test]
    fn undo_takes_the_stars_back_and_not_the_name_chosen_before() {
        let mut queue = PaidQueue::default();
        let now = Instant::now();
        let hidden = Some(PaidReactionPrivacy::Anonymous);
        queue.add(POST, 0, hidden, now);
        queue.add(POST, 3, Some(PaidReactionPrivacy::Default), now);
        assert_eq!(queue.undo(POST), 3);
        assert!(queue.note(now).is_none());
        let left = queue.get(POST).expect("the name is still sent");
        assert_eq!((left.stars, left.shown), (0, hidden));
        // A name chosen with the Stars goes with them.
        queue.add(OTHER, 3, hidden, now);
        assert_eq!(queue.undo(OTHER), 3);
        assert_eq!(queue.get(OTHER), None);
    }

    #[test]
    fn only_a_change_of_the_name_has_no_note() {
        let mut queue = PaidQueue::default();
        let now = Instant::now();
        queue.add(POST, 0, Some(PaidReactionPrivacy::Default), now);
        assert!(queue.note(now).is_none());
        assert!(queue.next_due().is_some());
    }

    #[test]
    fn the_first_three_have_the_own_stars_under_the_chosen_name() {
        let sender = |id: i64, stars, mine| PaidSender {
            peer: (id != 0).then_some(PeerId(id)),
            name: id.to_string(),
            stars,
            mine,
        };
        let me = Some(PaidReactionPrivacy::Default);
        let hidden = Some(PaidReactionPrivacy::Anonymous);
        let known = vec![sender(9, 100, None), sender(8, 50, None), sender(1, 20, me)];
        let ways = vec![sender(1, 0, me), sender(0, 0, hidden)];
        let info = PaidBoxInfo {
            channel: String::new(),
            max: 10_000,
            balance: None,
            shown: None,
            senders: PaidBoxInfo::senders_of([known, vec![sender(7, 30, None)]].concat(), ways),
        };
        let names = |shown, more| {
            let top = info.top(shown, more);
            top.iter()
                .map(|s| (s.name.clone(), s.stars))
                .collect::<Vec<_>>()
        };
        let pair = |name: &str, stars| (name.to_owned(), stars);
        assert_eq!(
            names(PaidReactionPrivacy::Default, 0),
            [pair("9", 100), pair("8", 50), pair("7", 30)]
        );
        assert_eq!(
            names(PaidReactionPrivacy::Anonymous, 60),
            [pair("9", 100), pair("0", 80), pair("8", 50)]
        );
    }
}
