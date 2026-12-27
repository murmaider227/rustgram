//! Messages in right-to-left scripts: they start on the right of the bubble and never run into the time.

use std::path::PathBuf;
use std::sync::Arc;

use egui::epaint::ClippedShape;
use egui::{CentralPanel, Context, FontData, Frame, Pos2, Rect, Shape};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::{MsgId, PeerKind};
use tg_text::{EntityInText, EntityType, TextWithEntities, utf16_len};
use tg_ui::soft_raster::{RenderOptions, render};

use super::message_text_state::time_needs_own_line;
use super::tests_perf_frame::{CountingBackend, PEER, message_with_text, new_context, raw_input};
use crate::history::inner::HistoryInnerWidget;
use crate::history::theme::HistoryColors;

const SHORT: &str = "سلام، خوبی؟";
const LONG: &str = "امروز جلسه ساعت ۱۰ صبح در دفتر برگزار می‌شود و همه اعضای گروه باید حضور داشته باشند. \
                    لطفاً گزارش را در Telegram بفرستید تا قبل از جلسه (حدود 45 دقیقه) آن را بخوانیم. ممنون!";

fn context() -> Context {
    let ctx = new_context();
    let mut defs = tg_ui::fonts::build_tdesktop_font_definitions();
    let fonts: [(&str, &[u8]); 2] = [
        (
            "arabic",
            include_bytes!("../../../tg-ui/tests/fonts/NotoSansArabic-subset.ttf"),
        ),
        (
            "hebrew",
            include_bytes!("../../../tg-ui/tests/fonts/NotoSansHebrew-subset.ttf"),
        ),
    ];
    for (name, bytes) in fonts {
        defs.font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
        for family in defs.families.values_mut() {
            family.push(name.to_owned());
        }
    }
    ctx.set_fonts(defs);
    ctx
}

fn chat(texts: Vec<TextWithEntities>) -> (CountingBackend, HistoryInnerWidget) {
    let messages = (1..)
        .zip(texts)
        .map(|(id, text)| message_with_text(id, text));
    let backend = CountingBackend::with_messages(messages.collect());
    let mut inner = HistoryInnerWidget::new();
    inner.load_peer(PEER, MsgId::SHOW_AT_END, &backend, PeerKind::User);
    (backend, inner)
}

/// The shapes of the settled chat.
fn painted(texts: Vec<TextWithEntities>) -> Vec<ClippedShape> {
    let ctx = context();
    let (mut backend, mut inner) = chat(texts);
    let peer = backend.peer();
    let colors = HistoryColors::from_palette(&Palette::day());
    let mut shapes = Vec::new();
    for frame in 0..8 {
        let mut out = ctx.run_ui(raw_input(f64::from(frame) / 60.0), |ui| {
            CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                let rect = ui.max_rect();
                let _ = inner.show(ui, rect, &peer, false, "", &colors, &mut backend);
            });
        });
        out.textures_delta.clear();
        shapes = std::mem::take(&mut out.shapes);
    }
    shapes
}

/// The rows of the painted text `text`, on the screen.
fn rows_of(shapes: &[ClippedShape], wanted: impl Fn(&str) -> bool) -> Vec<Rect> {
    shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::Text(text) if wanted(text.galley.text()) => Some(text),
            _ => None,
        })
        .flat_map(|text| {
            let rows = text.galley.rows.iter();
            rows.map(|row| row.rect().translate(text.pos.to_vec2()))
        })
        .collect()
}

/// "22:17", or "0:17" where the local time is after midnight.
fn is_time(text: &str) -> bool {
    text.split_once(':').is_some_and(|(hour, minute)| {
        matches!(hour.len(), 1 | 2) && minute.len() == 2 && minute.parse::<u8>().is_ok()
    })
}

#[test]
fn right_to_left_lines_start_together_and_leave_the_time_alone() {
    for text in [SHORT, LONG] {
        let shapes = painted(vec![TextWithEntities::simple(text)]);
        let rows = rows_of(&shapes, |painted| painted == text);
        assert!(!rows.is_empty(), "{text}");
        let right = rows[0].right();
        for row in &rows {
            assert!((row.right() - right).abs() <= 1.0, "{rows:?}");
        }
        let times = rows_of(&shapes, is_time);
        assert_eq!(times.len(), 1);
        for row in &rows {
            assert!(!row.shrink(1.0).intersects(times[0]), "{row:?} {times:?}");
        }
        // The text starts at the right edge of its bubble, where the time ends (the ticks are at most 24 px).
        assert!(
            (right - times[0].right()).abs() <= 24.0,
            "{right} {times:?}"
        );
    }
}

#[test]
fn the_last_paragraph_decides_where_the_time_goes() {
    let own_line = |text: &str| time_needs_own_line(&TextWithEntities::simple(text));
    assert!(own_line(SHORT));
    assert!(own_line("Hello\nسلام"));
    assert!(!own_line("سلام\nHello"));
    assert!(!own_line("Hello"));
}

#[test]
fn chat_picture() {
    let formatted = "متن پررنگ و لینک @durov و همین.";
    let range = |part: &str| {
        let at = formatted.find(part).expect("part");
        (utf16_len(&formatted[..at]) as i32, utf16_len(part) as i32)
    };
    let (bold, bold_len) = range("پررنگ");
    let (mention, mention_len) = range("@durov");
    let texts = vec![
        TextWithEntities::simple(LONG),
        TextWithEntities::simple("Latin text stays on the left."),
        TextWithEntities::simple(SHORT),
        TextWithEntities::with_entities(
            formatted.to_owned(),
            vec![
                EntityInText::new(EntityType::Bold, bold, bold_len),
                EntityInText::new(EntityType::Mention, mention, mention_len),
            ],
        ),
        TextWithEntities::simple("שלום לכולם, הפגישה ב-10:30 בבוקר"),
        TextWithEntities::simple("سلام\nHello from the second line\nשלום"),
    ];
    let (mut backend, mut inner) = chat(texts);
    let peer = backend.peer();
    let colors = HistoryColors::from_palette(&Palette::day());
    let mut options = RenderOptions::docs(460, 480, 2.0);
    options.passes = 8;
    let frame = render(&context(), &options, |ui| {
        let rect = Rect::from_min_size(Pos2::ZERO, ui.max_rect().size());
        let _ = inner.show(ui, rect, &peer, false, "", &colors, &mut backend);
    });
    // The picture shows people the result; the test above checks the places.
    assert!(frame.pixels.iter().any(|pixel| pixel[0] < 0x40));
    if let Some(folder) = std::env::var_os("BIDI_SNAP_DIR") {
        let path = PathBuf::from(folder).join("chat.png");
        frame.save_png(&path).expect("write the picture");
    }
}
