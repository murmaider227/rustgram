//! Joining a public group from a topic or from comments (`BottomControls::isJoinGroup`).

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::backend::HistoryBackend;
use super::sections_ui::HistorySectionKind;
use super::tests_places::{
    Place, ROOT, SIZE, Stage, chat, contents, open_with, settle, store_with,
};
use super::tests_topic_icons::topic;
use tg_app_core::stand_in::types::PeerId;

fn join_label() -> String {
    tg_lang::tr::lng_profile_join_group().to_uppercase()
}

#[test]
fn a_topic_and_comments_offer_to_join_the_group_they_are_in() {
    let group = PeerId(-1_000_000_009_002);
    for place in [Place::Topic, Place::Comments] {
        let mut store = store_with(place, contents());
        let lives_in = if place == Place::Comments {
            let mut info = store.peer_info(chat()).expect("the channel");
            info.summary.id = group;
            store.register_peer(info);
            store.ext.discussion_groups.insert(chat(), group);
            group
        } else {
            chat()
        };
        store.ext.outside.insert(lives_in);
        let mut harness = open_with(place, store, SIZE, false, false);
        let why = tg_lang::tr::lng_group_not_accessible();
        assert!(harness.query_by_label(&why).is_none(), "{place:?}");
        assert!(!harness.state().widget.is_field_shown(), "{place:?}");
        harness.get_by_label(&join_label()).click();
        settle(&mut harness);
        assert!(harness.state().store.ext.outside.is_empty(), "{place:?}");
        assert!(harness.query_by_label(&join_label()).is_none());
        assert!(harness.state().widget.is_field_shown(), "{place:?}");
    }
}

#[test]
fn who_is_not_in_the_group_is_offered_to_join_from_a_closed_topic_too() {
    let mut store = store_with(Place::Topic, contents());
    let mut closed = topic(ROOT.0, "Old plans", None);
    closed.is_closed = true;
    store.ext.forum_topics.insert(chat(), vec![closed]);
    store.ext.outside.insert(chat());
    let harness = open_with(Place::Topic, store, SIZE, false, false);
    assert!(harness.query_by_label(&join_label()).is_some());
}

#[test]
fn public_group_snapshot() {
    let Some(dir) = std::env::var_os("PLACES_SNAP_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).expect("create snap dir");
    let mut store = store_with(Place::Topic, contents());
    store.ext.outside.insert(chat());
    let topics = vec![
        topic(ROOT.0, "Routes", None),
        topic(31, "Weather", Some("5312345678901234567")),
        topic(32, "Gear", Some("🎒")),
    ];
    store.ext.forum_topics.insert(chat(), topics);
    let size = Vec2::new(720.0, 640.0);
    let mut harness = open_with(Place::Topic, store, size, false, true);
    let save = |harness: &mut Harness<'static, Stage>, name: &str| {
        harness.set_pixels_per_point(2.0);
        settle(harness);
        let picture = harness.render().expect("render");
        picture.save(dir.join(name)).expect("save snapshot");
    };
    save(&mut harness, "join_from_topic.png");
    let list = HistorySectionKind::ForumTopics { peer_id: chat() };
    harness.state_mut().widget.open_section(list);
    save(&mut harness, "topic_icons.png");
}
