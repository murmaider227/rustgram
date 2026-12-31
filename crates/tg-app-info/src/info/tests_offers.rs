//! What a profile offers to do with a channel or a bot.

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use tg_app_core::stand_in::types::PeerId;
use tg_data::ChatAdminRights;
use tg_lang::tr;

use crate::info::actions::{ChatRole, ProfileAction, ProfileActionsView};
use crate::info::backend::{BotOffers, InfoBackend, InfoPeerKind, PeerProfile, ProfileOffers};
use crate::info::colors::InfoColors;
use crate::info::cover::{CoverButton, cover_buttons};
use crate::info::mock::MockBackend;

fn peer(kind: InfoPeerKind) -> PeerProfile {
    let known = MockBackend::new().all_peers();
    let mut peer = known.into_iter().find(|p| p.kind == kind).expect("one");
    peer.can_edit = false;
    peer.linked_discussion_peer = None;
    peer.group_call = Default::default();
    peer
}

#[test]
fn a_channel_from_outside_can_be_joined_and_reported() {
    use CoverButton::{Gift, Join, Leave, Mute, Report};
    let channel = peer(InfoPeerKind::Channel);
    let outside = ProfileOffers {
        can_join: true,
        takes_gifts: true,
        ..ProfileOffers::default()
    };
    assert_eq!(
        cover_buttons(&channel, &outside, false, true),
        [Join, Mute, Gift]
    );
    let no_gifts = ProfileOffers {
        takes_gifts: false,
        ..outside
    };
    let buttons = cover_buttons(&channel, &no_gifts, false, true);
    assert_eq!(buttons, [Join, Mute, Report]);
    let inside = ProfileOffers::default();
    assert_eq!(cover_buttons(&channel, &inside, true, true), [Mute, Leave]);
}

#[test]
fn a_story_can_be_added_for_a_chat_the_account_may_post_for() {
    let offers = ProfileOffers {
        can_add_story: true,
        ..ProfileOffers::default()
    };
    let group = peer(InfoPeerKind::Supergroup);
    let buttons = cover_buttons(&group, &offers, true, true);
    assert_eq!(buttons[..2], [CoverButton::Mute, CoverButton::AddStory]);
}

/// The rows at the end of the profile, and what a click on `label` does.
fn clicked(peer: PeerProfile, offers: ProfileOffers, label: &str) -> Option<ProfileAction> {
    let mut harness = Harness::builder()
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .with_size(Vec2::new(400.0, 700.0))
        .build_ui_state(
            move |ui, picked: &mut Option<ProfileAction>| {
                let role = ChatRole {
                    am_in: !offers.can_join,
                    am_creator: false,
                };
                let colors = InfoColors::day();
                let act =
                    ProfileActionsView::show_footer_actions(ui, &peer, &offers, role, &colors);
                *picked = act.or(picked.take());
            },
            None,
        );
    harness.run_steps(2);
    harness.get_by_label(label).click();
    harness.run_steps(2);
    harness.state().clone()
}

fn bot(offers: BotOffers) -> ProfileOffers {
    ProfileOffers {
        bot: Some(offers),
        ..ProfileOffers::default()
    }
}

#[test]
fn the_rows_of_a_bot_do_what_they_say() {
    let who = || peer(InfoPeerKind::Bot);
    let joins = BotOffers {
        joins_groups: true,
        ..BotOffers::default()
    };
    let add = clicked(
        who(),
        bot(joins.clone()),
        &tr::lng_profile_invite_to_group(),
    );
    assert_eq!(add, Some(ProfileAction::AddBotToChat));

    // The policy: a page of the bot, its command, or the common one.
    let label = tr::lng_profile_bot_privacy();
    let own = BotOffers {
        privacy_url: "https://example.org/policy".to_owned(),
        privacy: Some("privacy".to_owned()),
        ..joins.clone()
    };
    let page = Some(ProfileAction::OpenLink(
        "https://example.org/policy".to_owned(),
    ));
    assert_eq!(clicked(who(), bot(own.clone()), &label), page);
    let told = BotOffers {
        privacy_url: String::new(),
        ..own
    };
    let command = Some(ProfileAction::TellBot("privacy".to_owned()));
    assert_eq!(clicked(who(), bot(told), &label), command);
    let common = Some(ProfileAction::OpenLink(tr::lng_profile_bot_privacy_url()));
    assert_eq!(clicked(who(), bot(joins), &label), common);
}

#[test]
fn a_channel_has_a_row_to_join_it() {
    let channel = peer(InfoPeerKind::Channel);
    let id = channel.id;
    let offers = ProfileOffers {
        can_join: true,
        ..ProfileOffers::default()
    };
    let joined = clicked(channel, offers, &tr::lng_profile_join_channel());
    assert_eq!(joined, Some(ProfileAction::Join(id)));
}

#[test]
fn a_bot_goes_only_where_the_account_can_add_it() {
    let mut group = peer(InfoPeerKind::Supergroup);
    let mut channel = peer(InfoPeerKind::Channel);
    let rights = ChatAdminRights::DELETE_MESSAGES;
    let offers = BotOffers {
        joins_groups: true,
        group_rights: rights,
        ..BotOffers::default()
    };
    (group.can_manage_admins, group.can_add_members) = (false, false);
    assert_eq!(offers.rights_in(&group), None);
    group.can_add_members = true;
    assert_eq!(offers.rights_in(&group), Some(ChatAdminRights::empty()));
    group.can_manage_admins = true;
    assert_eq!(offers.rights_in(&group), Some(rights));
    // A basic group knows administrators too.
    group.kind = InfoPeerKind::Group;
    assert_eq!(offers.rights_in(&group), Some(rights));
    group.can_manage_admins = false;
    assert_eq!(offers.rights_in(&group), Some(ChatAdminRights::empty()));
    group.kind = InfoPeerKind::Supergroup;
    // In a channel a bot is an administrator or not there at all.
    channel.can_manage_admins = true;
    assert_eq!(offers.rights_in(&channel), None);
    let asks = BotOffers {
        channel_rights: ChatAdminRights::POST_MESSAGES,
        ..offers
    };
    let given = asks.rights_in(&channel);
    assert_eq!(given, Some(ChatAdminRights::POST_MESSAGES));
    assert_ne!(channel.id, PeerId(0));
}
