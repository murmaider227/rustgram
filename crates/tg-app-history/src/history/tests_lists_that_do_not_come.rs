//! With a bad connection a page says that it loads, or that it could not be loaded; it does not
//! look empty.

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::backend::{HistoryBackend, ListState, ServerList};
use super::sections_ui::HistorySectionKind;
use super::tests_places::{
    PLACES, Place, SIZE, Stage, chat, contents, many, open_with, settle, store_with,
};
use super::tests_topic_icons::topic;
use tg_app_core::stand_in::types::MsgId;

fn loading() -> String {
    tg_lang::tr::lng_contacts_loading()
}

/// The lists of a chat, each with its page and what it says after a failure.
fn lists() -> [(ServerList, HistorySectionKind, &'static str); 3] {
    let peer_id = chat();
    [
        (
            ServerList::Topics(peer_id),
            HistorySectionKind::ForumTopics { peer_id },
            "The topics could not be loaded.",
        ),
        (
            ServerList::SavedChats(peer_id),
            HistorySectionKind::SavedSublists { peer_id },
            "The saved chats could not be loaded.",
        ),
        (
            ServerList::Pinned(peer_id, None),
            HistorySectionKind::Pinned {
                peer_id,
                topic_root_id: None,
            },
            "The pinned messages could not be loaded.",
        ),
    ]
}

fn open_list(
    list: ServerList,
    page: HistorySectionKind,
    state: ListState,
    picture: bool,
) -> Harness<'static, Stage> {
    let mut store = store_with(Place::Topic, contents());
    store.ext.saved_sublists.insert(chat(), Vec::new());
    store.ext.list_states.insert(list, state);
    let size = Vec2::new(720.0, 480.0);
    let mut harness = open_with(Place::Topic, store, size, false, picture);
    harness.state_mut().widget.open_section(page);
    settle(&mut harness);
    harness
}

fn says(harness: &Harness<'static, Stage>, text: &str) -> bool {
    harness.query_by_label_contains(text).is_some()
}

#[test]
fn a_list_that_loads_or_failed_does_not_look_empty() {
    for (list, page, failed) in lists() {
        let mut harness = open_list(list, page, ListState::Loading, false);
        // The pill over the chat background has no label of its own.
        let has_label = !matches!(list, ServerList::Pinned(..));
        if has_label {
            assert!(says(&harness, &loading()), "{list:?}");
            assert!(!says(&harness, failed), "{list:?}");
        }
        assert!(!says(&harness, "0 topics") && !says(&harness, "0 saved"));
        let states = &mut harness.state_mut().store.ext.list_states;
        states.insert(list, ListState::Failed);
        settle(&mut harness);
        if has_label {
            assert!(says(&harness, failed), "{list:?}");
            assert!(!says(&harness, &loading()), "{list:?}");
        }
        harness.state_mut().store.ext.list_states.clear();
        settle(&mut harness);
        assert!(!says(&harness, failed), "{list:?}: it came");
    }
}

#[test]
fn a_group_without_topics_says_so_only_when_they_were_loaded() {
    let (list, page, _) = lists()[0];
    let none = tg_lang::tr::lng_forum_no_topics();
    let mut harness = open_list(list, page, ListState::Loading, false);
    assert!(!says(&harness, &none));
    harness.state_mut().store.ext.list_states.clear();
    settle(&mut harness);
    assert!(says(&harness, &none));
    let topics = vec![topic(5, "Routes", None)];
    let ext = &mut harness.state_mut().store.ext;
    ext.forum_topics.insert(chat(), topics);
    settle(&mut harness);
    assert!(!says(&harness, &none) && says(&harness, "Routes"));
}

/// The chat itself, without its first page.
fn chat_without_a_page(picture: bool) -> Harness<'static, Stage> {
    let mut store = store_with(Place::Topic, contents());
    store.ext.refuse_chats = true;
    let size = Vec2::new(720.0, 480.0);
    let mut harness = open_with(Place::Topic, store, size, false, picture);
    let widget = &mut harness.state_mut().widget;
    widget.open_section(HistorySectionKind::Main(chat()));
    settle(&mut harness);
    settle(&mut harness);
    harness
}

#[test]
fn a_chat_whose_first_page_failed_says_so_and_opens_once_it_comes() {
    let mut harness = chat_without_a_page(false);
    let inner = harness.state().widget.inner();
    assert!(inner.first_page_missing());
    assert!(!inner.show_scroll_down_button(), "nothing is below");
    assert!(harness.state().widget.first_page.failed());
    harness.state_mut().store.ext.refuse_chats = false;
    settle(&mut harness);
    let widget = &harness.state().widget;
    let last = widget.inner().messages().last().map(|m| m.id);
    assert_eq!(last, Some(MsgId(2000)), "nobody had to click");
    assert!(!widget.first_page.failed());
    assert!(!widget.inner().show_scroll_down_button());
}

#[test]
fn an_empty_chat_is_not_a_failure() {
    let mut store = store_with(Place::Topic, contents());
    let mut info = store.peer_info(chat()).expect("the group");
    let empty = tg_app_core::stand_in::types::PeerId(-1_000_000_009_077);
    info.summary.id = empty;
    store.register_peer(info);
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    harness.state_mut().peer = empty;
    settle(&mut harness);
    let widget = &harness.state().widget;
    assert!(widget.inner().messages().is_empty());
    assert!(!widget.inner().first_page_missing());
    assert!(!widget.first_page.failed());
}

#[test]
fn lists_that_do_not_come_snapshot() {
    let Some(dir) = std::env::var_os("PLACES_SNAP_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).expect("create snap dir");
    let save = |harness: &mut Harness<'static, Stage>, name: String| {
        harness.set_pixels_per_point(2.0);
        settle(harness);
        let picture = harness.render().expect("render");
        picture.save(dir.join(name)).expect("save snapshot");
    };
    let names = ["topics", "saved", "pinned"];
    for (name, (list, page, _)) in names.iter().zip(lists()) {
        for state in [ListState::Loading, ListState::Failed] {
            let mut harness = open_list(list, page, state, true);
            save(
                &mut harness,
                format!("list_{name}_{state:?}.png").to_lowercase(),
            );
        }
    }
    save(&mut chat_without_a_page(true), "chat_failed.png".to_owned());
    for place in PLACES {
        let mut store = store_with(place, many(60));
        store.ext.refuse_pages = true;
        let size = Vec2::new(720.0, 480.0);
        let mut harness = open_with(place, store, size, false, true);
        save(&mut harness, format!("{place:?}_failed.png").to_lowercase());
    }
}
