//! The star under a post: a click, the note with "Undo", and the box.
//!
//! `paid_stars_snapshot` writes its pictures into `$PAID_STARS_SNAP_DIR` when that variable is set.

use egui::{PointerButton, Pos2, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use tg_text::TextWithEntities;

use super::backend::{HistoryBackend, HistoryMessage, HistoryPeerInfo, ReactionCounter};
use super::mock::MockHistoryStore;
use super::{HistoryAction, HistoryWidget};
use tg_app_core::chat_helpers::backend::PaidReactionPrivacy;
use tg_app_core::stand_in::strings::EnglishStrings;
use tg_app_core::stand_in::theme::{Palette, ThemeMode};
use tg_app_core::stand_in::types::{MsgId, PeerId, PeerKind, PeerSummary};

const SIZE: Vec2 = Vec2::new(560.0, 720.0);
const POST: MsgId = MsgId(41);
const PLAIN: MsgId = MsgId(42);

struct Stage {
    widget: HistoryWidget,
    store: MockHistoryStore,
    actions: Vec<HistoryAction>,
    night: bool,
    /// The place that sells Stars covers the window.
    shop: bool,
}

fn channel() -> PeerId {
    PeerId::from_channel(73_050)
}

fn button(emoji: &str, count: u32) -> ReactionCounter {
    ReactionCounter {
        emoji: emoji.to_owned(),
        count,
        chosen: false,
    }
}

fn store() -> MockHistoryStore {
    let mut store = MockHistoryStore::new();
    store.register_peer(HistoryPeerInfo {
        summary: PeerSummary {
            id: channel(),
            kind: PeerKind::Channel,
            title: "Night Shift Notes".to_owned(),
            status: "12,400 subscribers".to_owned(),
            username: None,
            phone_or_link: None,
            about: String::new(),
            initials: "NS".to_owned(),
            avatar_rgb: [0x5E, 0x72, 0xE4],
            muted: false,
            can_send: false,
            is_saved_messages: false,
        },
        typing_text: None,
        contact_status: None,
        unread_count: 0,
        can_pin: false,
        can_delete: false,
        link_base: String::new(),
    });
    let post = |id: MsgId, text: &str, reactions| HistoryMessage {
        id,
        peer_id: channel(),
        from_id: channel(),
        sender_name: "Night Shift Notes".to_owned(),
        date_unix: 1_795_340_000 + id.0 * 60,
        is_post: true,
        is_read: true,
        text: TextWithEntities::simple(text),
        reactions,
        ..HistoryMessage::default()
    };
    let text = "The night train is back: two new lines from Friday on, and tea is free again.";
    let row = vec![button("⭐", 0), button("👍", 230), button("🔥", 64)];
    store.push_message(channel(), post(POST, text, row));
    store.push_message(
        channel(),
        post(PLAIN, "A second post", vec![button("👍", 2)]),
    );
    store
}

fn open(store: MockHistoryStore, night: bool, picture: bool) -> Harness<'static, Stage> {
    let mut builder = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(0.05)
        .with_max_steps(8)
        .allow_missing_glyphs()
        .with_accessibility_check(false);
    if picture {
        builder = builder
            .with_pixels_per_point(2.0)
            .renderer(tg_test_support::serialized_wgpu_renderer());
    }
    let mut harness = builder
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, stage: &mut Stage| {
                let palette = Palette::for_mode(if stage.night {
                    ThemeMode::Night
                } else {
                    ThemeMode::Day
                });
                let action = stage.widget.show_with_backend(
                    ui,
                    channel(),
                    &mut stage.store,
                    false,
                    false,
                    false,
                    &palette,
                    &EnglishStrings,
                );
                stage.actions.extend(action);
                if stage.shop {
                    let _shop = tg_ui::over::Over::page(ui.ctx(), "shop");
                }
            },
            Stage {
                widget: HistoryWidget::new(),
                store,
                actions: Vec::new(),
                night,
                shop: false,
            },
        );
    steps(&mut harness, 16);
    harness
}

fn steps(harness: &mut Harness<'static, Stage>, count: usize) {
    for _ in 0..count {
        harness.step();
    }
}

fn click(harness: &mut Harness<'static, Stage>, pos: Pos2, button: PointerButton) {
    harness.event(egui::Event::PointerMoved(pos));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    steps(harness, 4);
}

fn press(harness: &mut Harness<'static, Stage>, label: &str) {
    let at = harness.get_by_label(label).rect().center();
    click(harness, at, PointerButton::Primary);
}

/// The star of the post, as the list shows it.
fn star(harness: &Harness<'static, Stage>) -> (u32, bool) {
    let list = harness.state().widget.list();
    let shown = list.messages().iter().find(|m| m.id == POST).expect("post");
    let star = &shown.reactions[0];
    assert_eq!(star.emoji, "⭐");
    (star.count, star.chosen)
}

fn waiting(harness: &Harness<'static, Stage>) -> Option<(MsgId, i32)> {
    let note = harness.state().store.stars.note()?;
    Some((note.post.1, note.stars))
}

#[test]
fn a_click_on_the_empty_star_sends_one_and_undo_takes_all_back() {
    let mut harness = open(store(), false, false);
    press(&mut harness, "⭐ 0");
    assert_eq!(star(&harness), (1, true));
    assert_eq!(waiting(&harness), Some((POST, 1)));
    press(&mut harness, "⭐ 1");
    assert_eq!(star(&harness), (2, true));
    assert_eq!(waiting(&harness), Some((POST, 2)));
    press(&mut harness, "Undo");
    assert_eq!(star(&harness), (0, false));
    assert_eq!(waiting(&harness), None);
    assert_eq!(harness.state().store.stars.balance, Some(1_250));
    assert!(harness.query_by_label("Undo").is_none());
}

#[test]
fn a_click_waits_for_the_balance_and_counts_once() {
    let mut store = store();
    store.stars.balance = None;
    let mut harness = open(store, false, false);
    press(&mut harness, "⭐ 0");
    press(&mut harness, "⭐ 0");
    assert_eq!(star(&harness), (0, false), "nothing is promised yet");
    harness.state_mut().store.stars.balance = Some(10);
    steps(&mut harness, 4);
    assert_eq!(star(&harness), (2, true));
    assert_eq!(harness.state().store.stars.balance, Some(8));
}

#[test]
fn too_few_stars_lead_to_the_place_where_they_are_sold() {
    let mut store = store();
    store.stars.balance = Some(0);
    let mut harness = open(store, false, false);
    press(&mut harness, "⭐ 0");
    assert_eq!(star(&harness), (0, false));
    assert_eq!(harness.state().actions, [HistoryAction::BuyStars]);
    let note = harness.state().widget.active_toast().map(str::to_owned);
    let note = note.expect("note");
    assert!(
        note.contains("1 Star Needed") && note.contains("Night Shift Notes"),
        "{note}"
    );
}

#[test]
fn where_nothing_is_sold_nothing_is_offered() {
    let mut store = store();
    store.stars.balance = Some(0);
    let mut harness = open(store, false, false);
    let sold = tg_ui::premium_sold::PremiumSold {
        possible: false,
        can_buy: false,
    };
    tg_ui::premium_sold::set_premium_sold(&harness.ctx, sold);
    press(&mut harness, "⭐ 0");
    assert_eq!(harness.state().actions, []);
    let note = harness.state().widget.active_toast().map(str::to_owned);
    assert_eq!(note, Some(tg_lang::tr::lng_credits_purchase_blocked()));
}

#[test]
fn the_other_button_opens_the_box_which_sends_the_chosen_stars() {
    let mut harness = open(store(), false, false);
    let at = harness.get_by_label("⭐ 0").rect().center();
    click(&mut harness, at, PointerButton::Secondary);
    assert!(harness.state().widget.is_star_box_open());
    assert!(
        harness.query_by_label("Reply").is_none(),
        "not the menu of the post too"
    );
    assert_eq!(waiting(&harness), None, "opening it sends nothing");
    press(&mut harness, "Show me in Top Senders");
    press(&mut harness, "Send 50");
    assert!(!harness.state().widget.is_star_box_open());
    assert_eq!(star(&harness), (50, true));
    let note = harness.state().store.stars.note().expect("note");
    assert_eq!((note.stars, note.anonymous), (50, true));
}

#[test]
fn the_box_sends_as_a_channel_and_closes_with_escape_without_paying() {
    let mut harness = open(store(), false, false);
    let open_box = |harness: &mut Harness<'static, Stage>| {
        let at = harness.get_by_label_contains("⭐").rect().center();
        click(harness, at, PointerButton::Secondary);
    };
    open_box(&mut harness);
    harness.key_press(egui::Key::Escape);
    steps(&mut harness, 3);
    assert!(!harness.state().widget.is_star_box_open());
    assert_eq!(harness.state().store.stars.balance, Some(1_250));

    // The own Stars are among the first three only when there are some.
    press(&mut harness, "⭐ 0");
    open_box(&mut harness);
    let me = harness.state().store.self_peer().1;
    press(&mut harness, &me);
    press(&mut harness, "Release Notes");
    press(&mut harness, "Send 50");
    let shown = harness.state().store.stars.shown;
    assert!(matches!(shown, PaidReactionPrivacy::Peer(_)), "{shown:?}");
    assert_eq!(waiting(&harness), Some((POST, 51)), "one payment");
}

#[test]
fn another_chat_does_not_get_the_stars_of_an_open_box() {
    let mut harness = open(store(), false, false);
    let at = harness.get_by_label("⭐ 0").rect().center();
    click(&mut harness, at, PointerButton::Secondary);
    harness.state_mut().widget.close_message_boxes();
    steps(&mut harness, 2);
    assert!(!harness.state().widget.is_star_box_open());
    assert_eq!(waiting(&harness), None);
}

fn open_box(harness: &mut Harness<'static, Stage>) {
    let at = harness.get_by_label_contains("⭐").rect().center();
    click(harness, at, PointerButton::Secondary);
    assert!(harness.state().widget.is_star_box_open());
}

#[test]
fn a_name_nobody_chose_is_not_sent_as_a_choice() {
    let mut store = store();
    store.stars.shown = PaidReactionPrivacy::Anonymous;
    let mut harness = open(store, false, false);
    open_box(&mut harness);
    press(&mut harness, "Send 50");
    let post = (channel(), POST);
    let waits = |harness: &Harness<'static, Stage>| {
        let waiting = harness.state().store.stars.queue.get(post);
        waiting.map(|w| (w.stars, w.shown))
    };
    assert_eq!(waits(&harness), Some((50, None)));
    open_box(&mut harness);
    press(&mut harness, "Show me in Top Senders");
    press(&mut harness, "Send 50");
    let named = Some(PaidReactionPrivacy::Default);
    assert_eq!(waits(&harness), Some((100, named)));
}

#[test]
fn a_box_with_too_few_stars_stays_with_what_was_chosen() {
    let mut store = store();
    store.stars.balance = Some(3);
    let mut harness = open(store, false, false);
    open_box(&mut harness);
    press(&mut harness, "Show me in Top Senders");
    press(&mut harness, "Send 50");
    assert_eq!(harness.state().actions, [HistoryAction::BuyStars]);
    assert!(harness.state().widget.is_star_box_open());
    // Under the shop it is not seen and not clicked, and it is back after it.
    harness.state_mut().shop = true;
    steps(&mut harness, 3);
    assert!(harness.query_by_label("Send 50").is_none());
    harness.state_mut().shop = false;
    steps(&mut harness, 3);
    harness.state_mut().store.stars.balance = Some(300);
    press(&mut harness, "Send 50");
    assert!(!harness.state().widget.is_star_box_open());
    let note = harness.state().store.stars.note().expect("note");
    assert_eq!((note.stars, note.anonymous), (50, true));
}

#[test]
fn the_list_of_reactions_shows_the_same_name_as_the_box() {
    let mut harness = open(store(), false, false);
    press(&mut harness, "⭐ 0");
    let stage = harness.state_mut();
    stage.store.stars.shown = PaidReactionPrivacy::Anonymous;
    let info = stage.store.peer_info(channel()).expect("chat");
    let (widget, store) = (&mut stage.widget, &mut stage.store);
    widget.open_who_reacted(POST, &info, store, 0.0);
    let list = widget.who_reacted_modal.as_ref().expect("list");
    assert_eq!(list.paid_privacy, Some(PaidReactionPrivacy::Anonymous));
}

#[test]
fn a_click_does_not_wait_for_the_balance_for_ever() {
    for in_box in [false, true] {
        let mut store = store();
        store.stars.balance = None;
        let mut harness = open(store, false, false);
        if in_box {
            open_box(&mut harness);
            press(&mut harness, "Send 50");
        } else {
            press(&mut harness, "⭐ 0");
        }
        steps(&mut harness, 110);
        let note = harness.state().widget.active_toast().map(str::to_owned);
        assert_eq!(note, Some(tg_app_core::user_error::stars_not_sent_text()));
        harness.state_mut().store.stars.balance = Some(100);
        steps(&mut harness, 4);
        assert_eq!(waiting(&harness), None, "nobody expects them any more");
        assert_eq!(harness.state().widget.is_star_box_open(), in_box);
    }
}

#[test]
fn a_click_that_waits_ends_with_its_chat() {
    let mut store = store();
    store.stars.balance = None;
    let mut harness = open(store, false, false);
    press(&mut harness, "⭐ 0");
    harness.state_mut().widget.close_message_boxes();
    harness.state_mut().store.stars.balance = Some(100);
    steps(&mut harness, 4);
    assert_eq!(waiting(&harness), None);
}

#[test]
fn paid_stars_snapshot() {
    let mut harness = open(store(), false, true);
    let save = |harness: &mut Harness<'static, Stage>, name: &str| {
        let picture = harness.render().expect("render");
        assert_eq!(picture.width(), SIZE.x as u32 * 2);
        if let Some(dir) = std::env::var_os("PAID_STARS_SNAP_DIR") {
            let path = std::path::PathBuf::from(dir).join(name);
            picture.save(path).expect("save");
        }
    };
    save(&mut harness, "point4-star-empty.png");
    press(&mut harness, "⭐ 0");
    press(&mut harness, "⭐ 1");
    press(&mut harness, "⭐ 2");
    steps(&mut harness, 30);
    save(&mut harness, "point4-star-note.png");
    let at = harness.get_by_label("⭐ 3").rect().center();
    click(&mut harness, at, PointerButton::Secondary);
    steps(&mut harness, 4);
    save(&mut harness, "point4-star-box.png");
    harness.state_mut().night = true;
    let me = harness.state().store.self_peer().1;
    press(&mut harness, &me);
    save(&mut harness, "point4-star-box-night.png");
}
