//! What a profile offers about a group, a channel or a bot: joining, gifts, stories, and what a bot
//! can be told.
//!
//! Port of the conditions in `TopBar::setupActions` (`info/profile/info_profile_top_bar.cpp`),
//! `ActionsFiller::addBotCommandActions` (`info/profile/info_profile_actions.cpp`) and `InviteToChatButton` (`info/profile/info_profile_values.cpp`).

use tg_app_core::info::backend::{BotOffers, ProfileOffers};
use tg_app_core::stand_in::types::PeerId;
use tg_data::{ChannelFlags, ChatAdminRights, Peer, PollData, Session, User};
use tg_lang::tr;

use crate::convert::to_data_peer;

fn command(user: &User, wanted: &str) -> Option<String> {
    let commands = &user.bot_info.as_ref()?.commands;
    let found = commands
        .iter()
        .find(|known| known.command.eq_ignore_ascii_case(wanted));
    found.map(|known| known.command.clone())
}

fn bot_offers(user: &User) -> Option<BotOffers> {
    let bot = user.bot_info.as_ref()?;
    // `InviteToChatButton`: not for these three.
    let is_special = user.is_verify_codes() || user.is_support() || user.is_replies_chat(false);
    let rights = |asked: ChatAdminRights| {
        if is_special {
            ChatAdminRights::empty()
        } else {
            asked
        }
    };
    Some(BotOffers {
        joins_groups: !bot.cant_join_groups && !is_special,
        group_rights: rights(bot.group_admin_rights),
        channel_rights: rights(bot.channel_admin_rights),
        help: command(user, "help"),
        settings: command(user, "settings"),
        privacy: command(user, "privacy"),
        privacy_url: bot.privacy_policy_url.clone(),
    })
}

/// See [`tg_app_core::info::backend::InfoBackend::profile_offers`].
pub(crate) fn profile_offers(session: &Session, peer_id: PeerId) -> ProfileOffers {
    match session.peer(to_data_peer(peer_id)) {
        Some(Peer::User(user)) => ProfileOffers {
            takes_gifts: !user.is_self() && !user.is_bot(),
            bot: bot_offers(user),
            ..ProfileOffers::default()
        },
        Some(Peer::Channel(channel)) => {
            let is_outside = !channel.am_in() && !channel.is_monoforum();
            ProfileOffers {
                // A channel in News is left or added to Chats under its posts.
                can_join: is_outside
                    && !channel.is_forbidden()
                    && !channel.flags.contains(ChannelFlags::IN_NEWS),
                takes_gifts: channel.is_broadcast()
                    && channel.flags.contains(ChannelFlags::STARGIFTS_AVAILABLE),
                can_add_story: channel.am_in()
                    && !channel.is_monoforum()
                    && channel.can_post_stories(),
                bot: None,
            }
        }
        _ => ProfileOffers::default(),
    }
}

/// The line under the question of a poll: what kind it is and how many voted.
pub(crate) fn poll_about(poll: &PollData) -> String {
    let voters = i64::from(poll.results.total_voters.unwrap_or(0));
    let kind = match (poll.closed, poll.quiz, poll.public_voters) {
        (true, ..) => tr::lng_polls_closed(),
        (_, true, true) => tr::lng_polls_public_quiz(),
        (_, true, false) => tr::lng_polls_anonymous_quiz(),
        (_, false, true) => tr::lng_polls_public(),
        (_, false, false) => tr::lng_polls_anonymous(),
    };
    let votes = if voters == 0 {
        tr::lng_polls_votes_none()
    } else if poll.quiz {
        tr::lng_polls_answers_count(voters)
    } else {
        tr::lng_polls_votes_count(voters)
    };
    format!("{kind} \u{b7} {votes}")
}
