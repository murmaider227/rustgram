//! Notifications of reactions to own messages and of votes in own polls.
//!
//! Port of `CheckReactionNotificationSchedule` and `CheckPollVoteNotificationSchedule`
//! (`history/history_item_helpers.cpp`) with `Api::ReactionsNotifySettings`
//! (`api/api_reactions_notify_settings.cpp`). The mute settings of who reacted, the rule of one
//! notification for a message in an hour and the texts are in the notification system.
//!
//! Internal design differs from tdesktop: there the settings are read when their page is opened,
//! and until then everybody's reactions are told, also when "Nobody" was chosen on the phone. Here
//! the first reaction asks for them and waits for the answer.

use std::time::{Duration, Instant};

use tg_app_core::notifications::backend::{IncomingNotifyEvent, ItemNotificationType};
use tg_app_core::settings::backend::{NotificationEventsSettings, ReactionsNotifyFrom};
use tg_data::{BlockStatus, FullMsgId, PeerId, ReactionId, Session};

use crate::bridge::LiveBridgeState;
use crate::session::LiveSession;

/// How long a notice waits for the settings of the account, or for whether the person is blocked.
const WAIT: Duration = Duration::from_secs(30);

/// What somebody did.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    Reaction(ReactionId),
    /// The text of the answer.
    Vote(String),
}

/// People who reacted to one message, or voted in it, at once.
#[derive(Debug, Clone)]
pub(crate) struct Notice {
    id: FullMsgId,
    from: Vec<(PeerId, Act)>,
    since: Instant,
}

impl Notice {
    pub(crate) fn reactions(id: FullMsgId, from: Vec<(PeerId, ReactionId)>) -> Self {
        let from = from.into_iter();
        Self {
            id,
            from: from.map(|(who, id)| (who, Act::Reaction(id))).collect(),
            since: tg_app_core::clock::now(),
        }
    }

    pub(crate) fn votes(id: FullMsgId, from: Vec<(PeerId, String)>) -> Self {
        let from = from.into_iter();
        Self {
            id,
            from: from.map(|(who, answer)| (who, Act::Vote(answer))).collect(),
            since: tg_app_core::clock::now(),
        }
    }

    /// Who is told of: the first one the settings allow.
    fn told(
        &self,
        session: &Session,
        settings: &NotificationEventsSettings,
    ) -> Option<(PeerId, &Act)> {
        let allowed = |who: PeerId, act: &Act| {
            let from = match act {
                Act::Reaction(_) => settings.message_reactions,
                Act::Vote(_) => settings.poll_votes,
            };
            match from {
                ReactionsNotifyFrom::All => true,
                ReactionsNotifyFrom::Contacts => session
                    .peer(who)
                    .and_then(tg_data::Peer::as_user)
                    .is_some_and(tg_data::User::is_contact),
                ReactionsNotifyFrom::None => false,
            }
        };
        let mut from = self.from.iter();
        from.find(|(who, act)| allowed(*who, act))
            .map(|(who, act)| (*who, act))
    }
}

/// The change stream heard of it; [`tell`] looks at it in the next frame.
pub(crate) fn arrived(state: &LiveBridgeState, notice: Notice) {
    if let Ok(mut notices) = state.reaction_notices.lock() {
        notices.push(notice);
    }
    state.notify_ui();
}

enum Verdict {
    Tell(Box<IncomingNotifyEvent>),
    /// It is not known whether this person is blocked.
    AskAbout(PeerId),
    Drop,
}

fn judge(
    session: &Session,
    notice: &Notice,
    settings: &NotificationEventsSettings,
    session_id: u64,
    state: &LiveBridgeState,
) -> Verdict {
    let Some((who, act)) = notice.told(session, settings) else {
        return Verdict::Drop;
    };
    let Some(message) = session.message(notice.id) else {
        return Verdict::Drop;
    };
    if let Act::Reaction(reaction) = act {
        // It was read or taken back meanwhile (`lookupUnreadReaction`).
        let recent = message.reactions.iter().flat_map(|r| &r.recent_reactors);
        let still =
            |r: &tg_data::RecentReactor| r.unread && r.peer_id == who && r.reaction == *reaction;
        if !recent.into_iter().any(still) {
            return Verdict::Drop;
        }
    }
    let Some(person) = session.peer(who) else {
        return Verdict::Drop;
    };
    let is_blocked = match person.common().block_status {
        BlockStatus::Unknown => return Verdict::AskAbout(who),
        status => status == BlockStatus::Blocked,
    };
    crate::notify_sync::want_settings_of_sender(session, who, state);
    let mut told = crate::convert::message_to_incoming_notification(session, message, session_id);
    told.sender_id = crate::convert::from_data_peer(who);
    told.sender_name = person.name().to_owned();
    told.sender_blocked = is_blocked;
    told.hides_reaction_sender = !settings.show_reaction_previews;
    match act {
        Act::Reaction(reaction) => {
            told.notification_type = ItemNotificationType::Reaction;
            told.reaction_emoji = match reaction {
                ReactionId::Emoji(emoji) => Some(emoji.clone()),
                ReactionId::Paid => Some("\u{2B50}".to_owned()),
                // `ComposeReactionEmoji`: the placeholder until the emoji is known.
                ReactionId::Custom(_) => None,
            };
        }
        Act::Vote(answer) => {
            told.notification_type = ItemNotificationType::PollVote;
            told.poll_vote_option = Some(answer.clone());
        }
    }
    Verdict::Tell(Box::new(IncomingNotifyEvent::Notification(Box::new(told))))
}

/// Gives the notification system what is ready.
pub(crate) fn tell(live: &LiveSession, session_id: u64) {
    // Votes come with the updates it hears, whatever is open.
    crate::history_sections::hear_updates(live);
    let state = live.bridge_state();
    let notices = state.reaction_notices.lock();
    let notices = notices.map_or_else(|_| Vec::new(), |mut notices| std::mem::take(&mut *notices));
    if notices.is_empty() {
        return;
    }
    let settings = crate::wp40_polish::fetch_notification_events_live(live);
    let is_known = live.cache.lock().is_ok_and(|c| c.notify_events_loaded);
    let now = tg_app_core::clock::now();
    let mut waiting = Vec::new();
    for notice in notices {
        let is_late = now.saturating_duration_since(notice.since) > WAIT;
        if !is_known && !is_late {
            waiting.push(notice);
            continue;
        }
        let verdict = live.read_session(|s| judge(s, &notice, &settings, session_id, state));
        match verdict {
            Verdict::Tell(event) => state.push_notify_event(*event),
            Verdict::AskAbout(who) if !is_late => {
                let peer = crate::convert::from_data_peer(who);
                live.load_named(format!("reaction of {}", peer.0), move |live| {
                    crate::profile_info_extras::load_full_peer(live, peer);
                    let known = live.read_session(|s| {
                        s.peer(who)
                            .is_some_and(|p| p.common().block_status != BlockStatus::Unknown)
                    });
                    // An error, and it is asked again after a pause.
                    known
                        .then_some(())
                        .ok_or_else(|| "it is not known who is blocked".to_owned())
                });
                waiting.push(notice);
            }
            Verdict::AskAbout(_) | Verdict::Drop => {}
        }
    }
    if !waiting.is_empty()
        && let Ok(mut notices) = state.reaction_notices.lock()
    {
        waiting.append(&mut notices);
        *notices = waiting;
    }
}
