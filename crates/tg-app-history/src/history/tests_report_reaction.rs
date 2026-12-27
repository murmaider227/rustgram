//! Whose reaction can be reported (`Api::GetReactionReportCapabilities`).

use super::backend::{HistoryBackend, HistoryMessage, ReactionCounter};
use super::inner::build_context_menu_items;
use super::tests_places::{Place, chat, contents, store_with};
use tg_app_core::stand_in::types::MsgId;
use tg_ui::widgets::menu::MenuItem;

fn menu_ids(reactions: Vec<ReactionCounter>) -> Vec<String> {
    // Reactions are reported in public groups.
    menu_ids_in(Some("garden_club"), reactions)
}

fn menu_ids_in(username: Option<&str>, reactions: Vec<ReactionCounter>) -> Vec<String> {
    let store = store_with(Place::Topic, contents());
    let mut info = store.peer_info(chat()).expect("group");
    info.summary.username = username.map(str::to_owned);
    let msg = HistoryMessage {
        id: MsgId(7),
        peer_id: chat(),
        reactions,
        ..HistoryMessage::default()
    };
    build_context_menu_items(&msg, &info, false)
        .iter()
        .filter_map(|item| match item {
            MenuItem::Action { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn only_a_reaction_of_somebody_else_can_be_reported() {
    let reaction = |emoji: &str, count, chosen| ReactionCounter {
        emoji: emoji.to_owned(),
        count,
        chosen,
    };
    let offers = |reactions| {
        menu_ids(reactions)
            .iter()
            .any(|id| id == "report_msg_reaction")
    };
    assert!(!offers(vec![reaction("👍", 1, true)]));
    assert!(!offers(vec![
        reaction("👍", 1, true),
        reaction("🔥", 1, true)
    ]));
    assert!(offers(vec![reaction("👍", 2, true)]));
    assert!(offers(vec![
        reaction("👍", 1, true),
        reaction("🔥", 1, false)
    ]));
    assert!(
        !menu_ids(vec![reaction("👍", 1, true)])
            .iter()
            .any(|id| id == "remove_participant_reactions")
    );
}

/// `GetReactionReportCapabilities`: `channel->isPublic()`.
#[test]
fn nothing_is_reported_in_a_private_group() {
    let by_others = vec![ReactionCounter {
        emoji: "\u{1F44D}".to_owned(),
        count: 2,
        chosen: true,
    }];
    let offers = |username| {
        let ids = menu_ids_in(username, by_others.clone());
        ids.iter().any(|id| id == "report_msg_reaction")
    };
    assert!(offers(Some("garden_club")));
    assert!(!offers(None));
}
