//! The dates in a chat with another language pack, in a zone other than UTC. Language and time zone
//! are one for the whole process, so this program has one test.

use egui::{Event, Shape, Vec2};
use egui_kittest::Harness;
use tg_app_core::history::backend::{HistoryMessage, HistoryPeerInfo};
use tg_app_core::stand_in::strings::EnglishStrings;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::{MsgId, PeerId, PeerKind, PeerSummary};
use tg_app_history::history::HistoryWidget;
use tg_app_history::history::mock::MockHistoryStore;
use tg_app_history::history::sections_ui::DEFAULT_SECTION_NOW_UNIX;

const PACK: &str = r#"
"lng_month_day" = "{day}. {month}";
"lng_month_day_year" = "{day}. {month} {year}";
"lng_month_day11" = "Novembers";
"lng_month_day10" = "Oktobers";
"#;
const CHAT: PeerId = PeerId::from_user(77);
const DAY: i32 = 86_400;
/// The step of a frame while a test only looks.
const FRAME: f32 = 0.05;

fn message(id: i32, date_unix: i32) -> HistoryMessage {
    HistoryMessage {
        id: MsgId(id),
        peer_id: CHAT,
        from_id: CHAT,
        date_unix,
        text: tg_text::TextWithEntities::simple(format!("message {id}\nwith\na\nfew\nlines")),
        is_read: true,
        ..HistoryMessage::default()
    }
}

type Chat = (HistoryWidget, MockHistoryStore);

fn texts(shape: &Shape, found: &mut Vec<(f32, String)>) {
    match shape {
        Shape::Text(text) => found.push((text.pos.y, text.galley.text().to_owned())),
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, found)),
        _ => {}
    }
}

/// The dates on screen, from the top.
fn dates(chat: &Harness<'_, Chat>) -> Vec<String> {
    let mut found = Vec::new();
    for shape in &chat.output().shapes {
        texts(&shape.shape, &mut found);
    }
    found.retain(|(_, text)| text.contains("Novembers") || text.contains("Oktobers"));
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, text)| text).collect()
}

fn frames(chat: &mut Harness<'_, Chat>, count: usize) {
    for _ in 0..count {
        chat.step();
    }
}

#[test]
fn the_dates_of_a_chat_are_local_and_in_the_language_of_the_program() {
    tg_history::datetime::set_utc_offset_override(Some(5 * 3600));
    tg_lang::with_current_mut(|lang| {
        lang.switch_to_custom_content("test.strings", "test.strings", PACK.as_bytes());
    });
    // Ten in the morning in UTC; 20:30 there is half past one of the next day here.
    let evening = DEFAULT_SECTION_NOW_UNIX - DAY + 37_800;
    let mut store = MockHistoryStore::new();
    store.register_peer(HistoryPeerInfo::from_summary(PeerSummary {
        id: CHAT,
        kind: PeerKind::User,
        title: "Robin Vale".to_owned(),
        status: String::new(),
        username: None,
        phone_or_link: None,
        about: String::new(),
        initials: "RV".to_owned(),
        avatar_rgb: [90, 120, 200],
        muted: false,
        can_send: true,
        is_saved_messages: false,
    }));
    for (id, date) in [
        (1, evening - 365 * DAY),
        (2, evening - 23 * DAY),
        (3, evening - 23 * DAY + 60),
        (4, evening - 23 * DAY + 120),
        (5, evening - DAY),
        (6, evening),
    ] {
        store.push_message(CHAT, message(id, date));
    }
    let mut chat = Harness::builder()
        .with_size(Vec2::new(520.0, 420.0))
        .with_step_dt(FRAME)
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(
            |ui, (widget, store): &mut Chat| {
                let palette = Palette::day();
                let strings = EnglishStrings;
                let _ = widget
                    .show_with_backend(ui, CHAT, store, false, false, false, &palette, &strings);
            },
            (HistoryWidget::new(), store),
        );
    frames(&mut chat, 10);
    assert_eq!(dates(&chat).last().expect("a date"), "22. Novembers");

    // A little up: the date of what is at the top floats over it, and goes after a second.
    let at = chat.ctx.content_rect().center();
    chat.event(Event::PointerMoved(at));
    let wheel = |chat: &mut Harness<'_, Chat>, up: f32| {
        chat.event(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: Vec2::new(0.0, up),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        });
    };
    wheel(&mut chat, 170.0);
    frames(&mut chat, 8);
    let while_moving = dates(&chat);
    frames(&mut chat, 40);
    let at_rest = dates(&chat);
    assert_eq!(
        while_moving.len(),
        at_rest.len() + 1,
        "{while_moving:?} {at_rest:?}"
    );
    assert_eq!(while_moving[1..], at_rest[..]);

    // The top of the chat: a date of last year has its year.
    wheel(&mut chat, 5000.0);
    frames(&mut chat, 60);
    assert_eq!(dates(&chat)[0], "22. Novembers 2025");
    assert_eq!(dates(&chat)[1], "30. Oktobers");

    // The chat stays open until the next year: what was of this year is of the last one now.
    chat.input_mut().time = Some(f64::from(150 * DAY));
    chat.step();
    chat.step();
    assert_eq!(dates(&chat)[1], "30. Oktobers 2026");
    tg_history::datetime::set_utc_offset_override(None);
}
