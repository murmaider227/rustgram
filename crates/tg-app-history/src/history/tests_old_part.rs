//! The messages from before a basic group became a supergroup in the list of the supergroup.

use tg_app_core::history::backend::{HistoryMessage, HistoryPeerInfo, HistorySlice};
use tg_app_core::stand_in::types::{MsgId, PeerId, PeerKind, PeerSummary};
use tg_core::settings::DoubleClickQuickAction;
use tg_text::TextWithEntities;
use tg_ui::widgets::menu::MenuItem;

use super::HistoryWidget;
use super::field_events::without_old_part;
use super::inner::{
    HistoryInnerWidget, InnerEvent, build_context_menu_items, can_moderate_message,
};
use super::mock::MockHistoryStore;
use super::quick_action::resolve_double_click_action;

const PEER: PeerId = PeerId::from_channel(7100);

fn old(id: i32) -> MsgId {
    MsgId(id).to_old_part().unwrap()
}

fn message(id: MsgId, text: &str) -> HistoryMessage {
    HistoryMessage {
        id,
        peer_id: PEER,
        from_id: PeerId::from_user(300),
        date_unix: 1_795_340_000,
        text: TextWithEntities::simple(text),
        ..HistoryMessage::default()
    }
}

fn group(can_delete: bool) -> HistoryPeerInfo {
    let mut info = HistoryPeerInfo::from_summary(PeerSummary {
        id: PEER,
        kind: PeerKind::Group,
        title: "Weekend plans".to_owned(),
        status: String::new(),
        username: None,
        phone_or_link: None,
        about: String::new(),
        initials: "WP".to_owned(),
        avatar_rgb: [0; 3],
        muted: false,
        can_send: true,
        is_saved_messages: false,
    });
    info.can_pin = true;
    info.can_delete = can_delete;
    info
}

fn items_of(message: &HistoryMessage, can_delete: bool) -> Vec<String> {
    build_context_menu_items(message, &group(can_delete), true)
        .into_iter()
        .filter_map(|item| match item {
            MenuItem::Action { id, .. } => Some(id),
            _ => None,
        })
        .collect()
}

/// `HistoryInner::showContextMenu` for a message of a deactivated group.
#[test]
fn the_menu_of_an_old_message_offers_what_the_old_group_allows() {
    let gone = ["pin", "copy_link", "moderate"];
    let new = items_of(&message(MsgId(2), "hi"), true);
    let mut own = message(old(2), "hi");
    let of_old = items_of(&own, true);
    for id in gone {
        assert!(new.iter().any(|i| i == id), "{id} for a new message");
        assert!(!of_old.iter().any(|i| i == id), "{id} for an old message");
    }
    for id in [
        "reply",
        "reply_quote",
        "copy_text",
        "forward",
        "delete",
        "report",
        "select",
    ] {
        assert!(of_old.iter().any(|i| i == id), "{id} for an old message");
    }
    // Everyone may delete a message of a basic group, for themselves.
    assert!(!items_of(&message(MsgId(2), "hi"), false).contains(&"delete".to_owned()));
    let without_rights = items_of(&own, false);
    let delete = without_rights.iter().filter(|i| *i == "delete").count();
    assert_eq!(delete, 1);
    // One's own message can be edited (`HistoryItem::canBeEdited` for a chat: `out()`).
    own.outgoing = true;
    assert!(items_of(&own, true).contains(&"edit".to_owned()));
    assert!(!can_moderate_message(&message(old(2), "hi"), &group(true)));
}

#[test]
fn a_double_click_answers_an_old_message_and_the_keys_pass_it_by() {
    let of = |id| resolve_double_click_action(DoubleClickQuickAction::Reply, &message(id, "a"), "");
    assert!(of(old(2)).is_some());
    assert!(of(MsgId(2)).is_some());
    let react =
        resolve_double_click_action(DoubleClickQuickAction::React, &message(old(2), "a"), "");
    assert!(react.is_some(), "a reaction can still be given");

    let list = [
        message(old(2), "a"),
        message(old(3), "b"),
        message(MsgId(2), "c"),
    ];
    assert_eq!(without_old_part(&list).len(), 1);
    assert_eq!(without_old_part(&list)[0].id, MsgId(2));
}

/// The same number in both parts names two messages: what is found, changed and removed is the
/// one that was meant.
#[test]
fn equal_numbers_in_both_parts_are_two_messages() {
    let mut inner = HistoryInnerWidget::new();
    let slice = HistorySlice {
        messages: vec![
            message(old(2), "old 2"),
            message(old(3), "old 3"),
            message(MsgId(2), "new 2"),
            message(MsgId(3), "new 3"),
        ],
        loaded_at_top: true,
        loaded_at_bottom: true,
        ..HistorySlice::default()
    };
    inner.apply_slice(PEER, slice, PeerKind::Group, true);
    let texts = |inner: &HistoryInnerWidget| -> Vec<String> {
        inner
            .messages()
            .iter()
            .map(|m| m.text.text.clone())
            .collect()
    };

    inner.update_message_in_place(message(old(3), "changed"));
    assert_eq!(texts(&inner), ["old 2", "changed", "new 2", "new 3"]);
    inner.remove_messages(&[old(2)], PeerKind::Group);
    assert_eq!(texts(&inner), ["changed", "new 2", "new 3"]);
    // What arrives goes below everything.
    inner.apply_live_added_message(message(MsgId(4), "new 4"), PeerKind::Group);
    assert_eq!(texts(&inner), ["changed", "new 2", "new 3", "new 4"]);

    inner.toggle_select_message(old(3));
    inner.select_range_to(MsgId(2));
    assert_eq!(inner.selected_msg_ids(), [old(3), MsgId(2)]);
    let copied = inner.extract_selected_text();
    assert!(copied.find("changed") < copied.find("new 2"), "{copied}");
}

/// The older part turns up after the chat was opened: only then there is more above.
#[test]
fn a_list_at_its_top_goes_on_when_an_older_part_is_found() {
    let mut inner = HistoryInnerWidget::new();
    let slice = |id| HistorySlice {
        messages: vec![message(id, "first")],
        loaded_at_top: true,
        loaded_at_bottom: true,
        ..HistorySlice::default()
    };
    inner.apply_slice(PEER, slice(MsgId(2)), PeerKind::Group, true);
    inner.older_messages_found();
    assert!(!inner.list().loaded_at_top);
    // The top of the older part is the top.
    inner.apply_slice(PEER, slice(old(1)), PeerKind::Group, true);
    inner.older_messages_found();
    assert!(inner.list().loaded_at_top);
}

/// The page around an old message did not come: the chat keeps what it shows.
#[test]
fn a_jump_that_finds_nothing_leaves_the_chat_as_it_is() {
    let mut inner = HistoryInnerWidget::new();
    let slice = HistorySlice {
        messages: vec![message(MsgId(2), "new 2"), message(MsgId(3), "new 3")],
        loaded_at_bottom: true,
        ..HistorySlice::default()
    };
    inner.apply_slice(PEER, slice, PeerKind::Group, true);
    // It has nothing of this chat.
    let backend = MockHistoryStore::new();
    inner.jump_to_message(old(7), &backend, PeerKind::Group, 0);
    assert_eq!(inner.messages().len(), 2);
    assert!(inner.list().loaded_at_bottom);
}

/// The rights of an admin are those of the supergroup: nobody is moderated in the old group.
#[test]
fn reactions_of_others_are_not_removed_in_the_old_group() {
    let mut widget = HistoryWidget::new();
    let mut backend = MockHistoryStore::new();
    for (id, can_remove) in [(MsgId(2), true), (old(2), false)] {
        widget.handle_inner_events(
            &egui::Context::default(),
            vec![InnerEvent::OpenWhoReacted(id)],
            PEER,
            &group(true),
            None,
            &mut backend,
            0.0,
            0,
        );
        let list = widget.who_reacted_modal.take().expect("who reacted");
        assert_eq!(list.can_moderate, can_remove, "{id:?}");
    }
}
