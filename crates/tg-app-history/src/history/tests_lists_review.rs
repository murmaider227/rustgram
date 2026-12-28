//! Lists to their end, and what a review of the lists that load in the background found.

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::backend::{HistoryBackend, ListState, ServerList};
use super::inner::only_other_reactor;
use super::sections_ui::HistorySectionKind;
use super::tests_places::{
    OWN, Place, SIZE, Stage, bubble, chat, contents, message, open_with, settle, store_with,
};
use super::tests_topic_icons::topic;
use tg_app_core::history::sections_model::{ForumTopic, SavedSublist};
use tg_app_core::stand_in::types::{MsgId, PeerId, PeerKind};

fn many_topics(count: i32) -> Vec<ForumTopic> {
    let topics = (2..2 + count).rev();
    topics
        .map(|id| topic(id, &format!("Topic {id}"), None))
        .collect()
}

fn topics() -> ServerList {
    ServerList::Topics(chat())
}

fn topics_page(shown: Vec<ForumTopic>, total: Option<usize>) -> Harness<'static, Stage> {
    let mut store = store_with(Place::Topic, contents());
    store.ext.forum_topics.insert(chat(), shown);
    if let Some(total) = total {
        store.ext.list_totals.insert(topics(), total);
    }
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    let page = HistorySectionKind::ForumTopics { peer_id: chat() };
    harness.state_mut().widget.open_section(page);
    settle(&mut harness);
    harness
}

fn says(harness: &Harness<'static, Stage>, text: &str) -> bool {
    harness.query_all_by_label_contains(text).next().is_some()
}

fn asked(harness: &Harness<'static, Stage>) -> usize {
    harness.state().store.ext.asked_for_more.borrow().len()
}

fn scroll_down(harness: &mut Harness<'static, Stage>, by: f32) {
    harness.event(egui::Event::PointerMoved(egui::pos2(300.0, 500.0)));
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, -by),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    });
    settle(harness);
}

#[test]
fn the_next_page_of_topics_is_asked_for_near_the_end_and_only_there() {
    // Two hundred rows are far more than the three screens that are loaded ahead.
    let mut harness = topics_page(many_topics(200), Some(640));
    assert_eq!(asked(&harness), 0, "the end is far away");
    scroll_down(&mut harness, 100_000.0);
    assert!(asked(&harness) > 0);
    let states = &mut harness.state_mut().store.ext.list_states;
    states.insert(topics(), ListState::Loading);
    settle(&mut harness);
    assert!(says(&harness, &tg_lang::tr::lng_contacts_loading()));
    let states = &mut harness.state_mut().store.ext.list_states;
    states.insert(topics(), ListState::Failed);
    settle(&mut harness);
    assert!(says(&harness, "The topics could not be loaded."));
    // Everything came.
    let ext = &mut harness.state_mut().store.ext;
    ext.list_states.clear();
    ext.list_totals.clear();
    ext.asked_for_more.borrow_mut().clear();
    settle(&mut harness);
    assert_eq!(asked(&harness), 0);
    assert!(!says(&harness, "could not be loaded"));
}

#[test]
fn a_first_page_shorter_than_the_window_goes_on_by_itself() {
    let harness = topics_page(many_topics(5), Some(60));
    assert!(asked(&harness) > 0);
}

#[test]
fn saved_chats_go_on_to_their_end_too() {
    let mut harness = topics_page(many_topics(5), None);
    let list = ServerList::SavedChats(chat());
    let chat_of = |id: i64| SavedSublist {
        sublist_peer_id: PeerId(id),
        title: format!("Person {id}"),
        initials: "P".to_owned(),
        avatar_rgb: [1, 2, 3],
        is_my_notes: false,
        is_pinned: false,
        message_count: 0,
        last_preview: "note".to_owned(),
        last_date_unix: 1,
    };
    let ext = &mut harness.state_mut().store.ext;
    ext.saved_sublists
        .insert(chat(), (1..=20).map(chat_of).collect());
    ext.list_totals.insert(list, 90);
    let page = HistorySectionKind::SavedSublists { peer_id: chat() };
    harness.state_mut().widget.open_section(page);
    settle(&mut harness);
    let more = harness.state().store.ext.asked_for_more.borrow().clone();
    assert!(
        more.iter().all(|asked| *asked == list) && !more.is_empty(),
        "{more:?}"
    );
}

#[test]
fn the_search_asks_the_server_once_nobody_types_and_only_for_missing_topics() {
    for total in [Some(640), None] {
        let mut harness = topics_page(many_topics(20), total);
        let store = &mut harness.state_mut().store;
        store
            .ext
            .findable_topics
            .insert("route".to_owned(), vec![MsgId(7)]);
        harness.get_by_label("Search").click();
        settle(&mut harness);
        for typed in ["r", "ro", "route"] {
            harness.state_mut().widget.forum_topics.search_query = typed.to_owned();
            harness.step();
        }
        // Steps of 0.05 s: 0.8 s have passed.
        settle(&mut harness);
        for _ in 0..16 {
            harness.step();
        }
        let searches = harness.state().store.ext.topic_searches.borrow().clone();
        if total.is_none() {
            assert!(searches.is_empty(), "all topics are here");
            assert!(says(&harness, &tg_lang::tr::lng_search_tab_no_results()));
            continue;
        }
        assert!(!searches.is_empty());
        assert!(
            searches.iter().all(|query| query == "route"),
            "{searches:?}"
        );
        assert!(says(&harness, "Topic 7"), "found by the server");
        assert!(!says(&harness, "Topic 9"));
    }
}

/// `Session::applyPinnedTopics`: the order is the one the pins were put in.
#[test]
fn pinned_topics_keep_their_order() {
    let mut shown = many_topics(6);
    for (at, id) in [3, 6, 1].into_iter().enumerate() {
        let mut pinned = topic(id, &format!("Pinned {id}"), None);
        pinned.is_pinned = true;
        pinned.is_general = id == 1;
        shown.retain(|t| t.root_id.0 != id);
        shown.insert(at, pinned);
    }
    let harness = topics_page(shown, None);
    let top = |label: &str| harness.get_by_label(label).rect().top();
    assert!(top("Pinned 3") < top("Pinned 6") && top("Pinned 6") < top("Pinned 1"));
    assert!(
        top("Pinned 1") < top("Topic 7"),
        "then the others, the newest first"
    );
    assert!(top("Topic 7") < top("Topic 5"));
}

/// The first page did not come, and somebody writes: one message is not the whole chat.
#[test]
fn a_new_message_does_not_stand_for_a_chat_that_was_not_loaded() {
    let mut store = store_with(Place::Topic, contents());
    store.ext.refuse_chats = true;
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    let widget = &mut harness.state_mut().widget;
    widget.open_section(HistorySectionKind::Main(chat()));
    settle(&mut harness);
    let widget = &mut harness.state_mut().widget;
    assert!(widget.inner().first_page_missing());
    let news = message(3000, "news");
    let taken = widget
        .inner_mut()
        .apply_live_added_message(news, PeerKind::Group);
    assert!(
        !taken && widget.inner().first_page_missing(),
        "it is asked for again"
    );
}

#[test]
fn whose_reaction_it_is_is_not_guessed() {
    let mut store = store_with(Place::Topic, contents());
    let reactors = &mut store.ext.reactors;
    reactors.insert(MsgId(1), vec![PeerId(1), PeerId(11)]);
    reactors.insert(MsgId(2), vec![PeerId(1), PeerId(11), PeerId(12)]);
    reactors.insert(MsgId(3), vec![PeerId(1)]);
    let other = |id| only_other_reactor(&store as &dyn HistoryBackend, chat(), MsgId(id));
    assert_eq!(other(1), Some(PeerId(11)));
    assert_eq!(other(2), None, "the person chooses");
    assert_eq!(other(3), None);
    assert_eq!(other(4), None, "no answer: not the author of the message");
}

#[test]
fn a_basic_group_that_was_left_offers_no_button_to_join() {
    let join = tg_lang::tr::lng_profile_join_group().to_uppercase();
    for (peer, offered) in [(chat(), true), (PeerId::from_chat(9_001), false)] {
        let mut store = store_with(Place::Topic, contents());
        let mut info = store.peer_info(chat()).expect("the group");
        info.summary.id = peer;
        info.summary.can_send = false;
        store.register_peer(info);
        store.push_message(peer, message(5, "bye"));
        store.ext.outside.insert(peer);
        let mut harness = open_with(Place::Topic, store, SIZE, false, false);
        harness.state_mut().peer = peer;
        let page = HistorySectionKind::Main(peer);
        harness.state_mut().widget.open_section(page);
        settle(&mut harness);
        let caps = harness.state().store.peer_menu_caps(peer).expect("caps");
        let basic = caps.kind == tg_app_core::history::peer_menu::PeerMenuKind::BasicGroup;
        assert_eq!(basic, !offered);
        if !offered {
            assert!(
                harness.query_by_label(&join).is_none(),
                "nobody can join it"
            );
        }
    }
}

/// What flies belongs to the messages it flies over.
#[test]
fn a_reaction_in_flight_ends_with_its_chat() {
    let store = store_with(Place::Topic, contents());
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    super::tests_reaction_flight::react(&mut harness, OWN);
    let mut flies = false;
    for _ in 0..4 {
        flies |= harness.state().widget.reaction_flight_path().is_some();
        harness.step();
    }
    assert!(flies);
    let _ = bubble(&harness, OWN);
    let page = HistorySectionKind::ForumTopics { peer_id: chat() };
    harness.state_mut().widget.open_section(page);
    harness.step();
    let widget = &harness.state().widget;
    assert!(widget.reaction_flight_path().is_none());
    assert!(widget.reactions_picker.active_bursts.is_empty());
}

/// `ApiWrap::joinChannel`: the reader stays where they are.
#[test]
fn joining_does_not_throw_the_reader_to_the_end() {
    let mut store = store_with(Place::Topic, contents());
    let mut info = store.peer_info(chat()).expect("the group");
    info.summary.can_send = false;
    store.register_peer(info);
    for id in 3_000..3_080 {
        store.push_message(chat(), message(id, "One of many messages"));
    }
    store.ext.outside.insert(chat());
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    let page = HistorySectionKind::Main(chat());
    harness.state_mut().widget.open_section(page);
    settle(&mut harness);
    scroll_down(&mut harness, -1_500.0);
    let at = |harness: &Harness<'static, Stage>| {
        harness
            .state()
            .widget
            .inner()
            .top_visible_message()
            .expect("a message")
    };
    let before = at(&harness);
    assert!(harness.state().widget.inner().show_scroll_down_button());
    let join = tg_lang::tr::lng_profile_join_group().to_uppercase();
    harness.get_by_label(&join).click();
    settle(&mut harness);
    assert!(
        harness.state().store.ext.outside.is_empty(),
        "it was asked for"
    );
    assert_eq!(at(&harness), before);
}

fn topic_list_menu(shown: Vec<ForumTopic>, row: &str) -> Harness<'static, Stage> {
    let mut harness = topics_page(shown, None);
    harness.get_by_label_contains(row).click_secondary();
    settle(&mut harness);
    harness
}

fn choose(harness: &mut Harness<'static, Stage>, row: &str) {
    harness.get_by_label(row).click();
    settle(harness);
}

fn shown_topic(harness: &Harness<'static, Stage>, id: i32) -> ForumTopic {
    let topics = harness.state().store.forum_topics(chat());
    let topic = topics.into_iter().find(|t| t.root_id == MsgId(id));
    topic.expect("the topic")
}

/// A right click opens the menu; nothing happens to the topic before something is chosen in it.
#[test]
fn a_right_click_on_a_topic_opens_its_menu() {
    use tg_lang::tr;
    let mut harness = topic_list_menu(many_topics(3), "Topic 3");
    let before = shown_topic(&harness, 3);
    assert!(!before.is_closed && !before.is_pinned);
    choose(&mut harness, &tr::lng_forum_topic_close());
    assert!(shown_topic(&harness, 3).is_closed);
    assert!(!says(&harness, &tr::lng_forum_topic_reopen()), "closed");

    harness.get_by_label_contains("Topic 3").click_secondary();
    settle(&mut harness);
    choose(&mut harness, &tr::lng_context_pin_to_top());
    assert!(shown_topic(&harness, 3).is_pinned);

    // Escape closes the menu alone.
    harness.get_by_label_contains("Topic 2").click_secondary();
    settle(&mut harness);
    assert!(says(&harness, &tr::lng_forum_topic_reopen()) || says(&harness, "Close Topic"));
    harness.key_press(egui::Key::Escape);
    settle(&mut harness);
    assert!(!says(&harness, &tr::lng_forum_topic_close()));
    assert!(says(&harness, "Topic 2"), "the list stays");
}

/// The tabs are over all messages of the group, too: their menu opens there.
#[test]
fn the_menu_of_a_tab_opens_over_all_messages() {
    use tg_lang::tr;
    let mut store = store_with(Place::Topic, contents());
    store.ext.forum_topics.insert(chat(), many_topics(3));
    let mut harness = open_with(Place::Topic, store, SIZE, false, false);
    harness.state_mut().widget.close_section();
    settle(&mut harness);
    let tab = harness.get_by_role_and_label(egui::accesskit::Role::Tab, "Topic 3");
    tab.click_secondary();
    settle(&mut harness);
    choose(&mut harness, &tr::lng_forum_topic_close());
    assert!(shown_topic(&harness, 3).is_closed);
}

/// Somebody else deletes the topic that is open: its page goes back to the list.
#[test]
fn a_topic_that_is_deleted_elsewhere_does_not_stay_open() {
    let mut harness = topics_page(many_topics(3), None);
    let page = |id: i32| HistorySectionKind::ForumTopicHistory {
        peer_id: chat(),
        topic_root_id: MsgId(id),
    };
    harness.state_mut().widget.open_section(page(3));
    settle(&mut harness);
    let ext = &mut harness.state_mut().store.ext;
    ext.deleted_topics.insert((chat(), MsgId(4)));
    settle(&mut harness);
    let shown = |harness: &Harness<'static, Stage>| harness.state().widget.active_section();
    assert_eq!(shown(&harness), Some(page(3)), "another one was deleted");
    let ext = &mut harness.state_mut().store.ext;
    ext.deleted_topics.insert((chat(), MsgId(3)));
    settle(&mut harness);
    let list = HistorySectionKind::ForumTopics { peer_id: chat() };
    assert_eq!(shown(&harness), Some(list));
}

/// `lng_forum_pin_limit`: the sixth is not pinned.
#[test]
fn no_more_topics_are_pinned_than_the_server_allows() {
    let mut topics = many_topics(7);
    for topic in &mut topics[..5] {
        topic.is_pinned = true;
    }
    let free = topics[6].root_id.0;
    let mut harness = topic_list_menu(topics, &format!("Topic {free}"));
    choose(&mut harness, &tg_lang::tr::lng_context_pin_to_top());
    assert!(!shown_topic(&harness, free).is_pinned);
}

/// Another device pins a topic while a tab is held: the tab that is held is the one that moves.
#[test]
fn a_tab_that_is_dragged_stays_the_same_when_the_list_changes() {
    let mut topics = many_topics(5);
    for topic in &mut topics[..3] {
        topic.is_pinned = true;
    }
    let ids: Vec<_> = topics.iter().map(|t| t.root_id).collect();
    let held = topics[1].clone();
    let last = topics[2].title.clone();
    let mut harness = topics_page(topics, None);
    let page = HistorySectionKind::ForumTopicHistory {
        peer_id: chat(),
        topic_root_id: held.root_id,
    };
    harness.state_mut().widget.open_section(page);
    settle(&mut harness);
    let tab = |harness: &Harness<'static, Stage>, title: &str| {
        let tab = harness.get_by_role_and_label(egui::accesskit::Role::Tab, title);
        tab.rect().center()
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let from = tab(&harness, &held.title);
    let near = from + Vec2::new(12.0, 0.0);
    for event in [
        egui::Event::PointerMoved(from),
        button(from, true),
        egui::Event::PointerMoved(near),
    ] {
        harness.event(event);
        harness.step();
    }
    // The fourth topic is pinned elsewhere, and comes first.
    let shown = harness.state_mut().store.ext.forum_topics.get_mut(&chat());
    let shown = shown.expect("topics");
    let mut pinned = shown.remove(3);
    pinned.is_pinned = true;
    shown.insert(0, pinned);
    harness.step();
    let to = tab(&harness, &last);
    for event in [egui::Event::PointerMoved(to), button(to, false)] {
        harness.event(event);
        harness.step();
    }
    settle(&mut harness);
    let order: Vec<_> = harness.state().store.forum_topics(chat())[..4]
        .iter()
        .map(|t| t.root_id)
        .collect();
    assert_eq!(order, [ids[3], ids[0], ids[2], ids[1]]);
}

/// A pinned tab is dragged to the place of another pinned one (`SubsectionSliderReorder`).
#[test]
fn pinned_tabs_change_places_when_dragged() {
    let mut topics = many_topics(4);
    for topic in &mut topics[..2] {
        topic.is_pinned = true;
    }
    let (first, second) = (topics[0].clone(), topics[1].clone());
    let mut harness = topics_page(topics, None);
    let page = HistorySectionKind::ForumTopicHistory {
        peer_id: chat(),
        topic_root_id: first.root_id,
    };
    harness.state_mut().widget.open_section(page);
    settle(&mut harness);
    let tab = |harness: &Harness<'static, Stage>, title: &str| {
        let tab = harness.get_by_role_and_label(egui::accesskit::Role::Tab, title);
        tab.rect().center()
    };
    let (from, to) = (tab(&harness, &first.title), tab(&harness, &second.title));
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for event in [
        egui::Event::PointerMoved(from),
        button(from, true),
        egui::Event::PointerMoved(from.lerp(to, 0.5)),
        egui::Event::PointerMoved(to),
        button(to, false),
    ] {
        harness.event(event);
        harness.step();
    }
    settle(&mut harness);
    let ids: Vec<_> = harness.state().store.forum_topics(chat())[..2]
        .iter()
        .map(|t| t.root_id)
        .collect();
    assert_eq!(ids, [second.root_id, first.root_id]);
    assert_eq!(harness.state().widget.active_section(), Some(page));
}
