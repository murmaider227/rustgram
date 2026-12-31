//! Chat list rows with right-to-left names and previews: both start on the right.
//!
//! With `$BIDI_SNAP_DIR` set the picture of the rows is saved there.

use std::sync::Arc;

use egui::{Context, FontData, Pos2, Rect, Shape, Vec2};
use tg_app_core::stand_in::theme::{Palette, ThemeMode};
use tg_app_core::stand_in::types::{FilterId, PeerId};
use tg_ui::soft_raster::{RenderOptions, render};

use crate::dialogs::backend::{
    DialogItem, DialogListQuery, DialogPeerKind, DialogsBackend, SpecialRowKind,
};
use crate::dialogs::layout::{DialogColors, RowPaintState, paint_dialog_row};
use crate::dialogs::mock::{MOCK_NOW, MockDialogsStore};

const ROW_W: f32 = 340.0;
const ROW_H: f32 = 62.0;

fn context() -> Context {
    let ctx = Context::default();
    tg_ui::fonts::register_tdesktop_fonts(&ctx);
    let mut defs = tg_ui::fonts::build_tdesktop_font_definitions();
    defs.font_data.insert(
        "arabic".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../tg-ui/tests/fonts/NotoSansArabic-subset.ttf"
        ))),
    );
    for family in defs.families.values_mut() {
        family.push("arabic".to_owned());
    }
    ctx.set_fonts(defs);
    ctx
}

fn row(title: &str, message: &str) -> DialogItem {
    let store = MockDialogsStore::new();
    let slice = store.dialog_slice(DialogListQuery::Filter(FilterId::ALL), 0, 40);
    let mut item = slice
        .entries
        .into_iter()
        .find(|item| item.special == SpecialRowKind::None && !item.last_message.is_empty())
        .expect("a plain mock row");
    item.peer_id = PeerId::from_user(9_729_721);
    item.kind = DialogPeerKind::User;
    item.title = title.to_owned();
    item.last_message = message.to_owned();
    item.last_message_spoilers = Vec::new();
    item.last_sender = None;
    item.media_preview = None;
    item.draft = None;
    item.typing = None;
    item.verified = false;
    item.premium = false;
    item.emoji_status_id = None;
    item.muted = false;
    item.badges = Default::default();
    item
}

fn paint(ui: &egui::Ui, rows: &[DialogItem]) {
    let palette = Palette::for_mode(ThemeMode::Day);
    let colors = DialogColors::new(&palette);
    let painter = ui.painter().clone();
    for (i, item) in rows.iter().enumerate() {
        let rect = Rect::from_min_size(Pos2::new(0.0, i as f32 * ROW_H), Vec2::new(ROW_W, ROW_H));
        let state = RowPaintState::default();
        let _ = paint_dialog_row(&painter, rect, item, MOCK_NOW, state, &palette, &colors);
    }
}

/// Where the first line of the painted text is that `wanted` says yes to.
fn place_of(rows: &[DialogItem], wanted: impl Fn(&str) -> bool) -> Rect {
    let ctx = context();
    let mut found = None;
    for _ in 0..2 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| paint(ui, rows));
        output.textures_delta.clear();
        found = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                Shape::Text(text) if wanted(text.galley.text()) => {
                    Some(text.galley.rows[0].rect().translate(text.pos.to_vec2()))
                }
                _ => None,
            });
    }
    found.expect("the text is painted")
}

#[test]
fn right_to_left_names_and_previews_start_on_the_right() {
    let persian = [row("سارا محمدی", "فردا می‌بینمت")];
    let latin = [row("Sara", "See you")];
    let left = place_of(&latin, |text| text == "Sara").left();
    let time = place_of(&latin, |text| text.contains(':') || text.contains('.'));

    assert_eq!(place_of(&latin, |text| text == "See you").left(), left);
    let name = place_of(&persian, |text| text == "سارا محمدی");
    assert!(name.left() > left + 40.0, "{name:?}");
    assert!(name.right() <= time.left(), "{name:?} {time:?}");
    let preview = place_of(&persian, |text| text.starts_with("فردا"));
    assert!(preview.right() > name.right(), "{preview:?} {name:?}");
    assert!(preview.right() <= ROW_W);
}

/// The mute icon is an experimental option of the original that is off: a muted chat looks like
/// any other (`kOptionDialogsMuteIcon` in `dialogs/ui/dialogs_layout.cpp`).
#[test]
fn a_muted_chat_has_its_name_where_others_have() {
    let mut muted = row("سارا", "Hi");
    muted.muted = true;
    let loud = [row("سارا", "Hi")];
    assert_eq!(
        place_of(&[muted], |text| text == "سارا"),
        place_of(&loud, |text| text == "سارا")
    );
}

#[test]
fn rows_picture() {
    let rows = [
        row(
            "سارا محمدی",
            "فردا ساعت ۱۰ در دفتر می‌بینمت، گزارش را هم بیاور لطفاً",
        ),
        row("گروه خانواده", "Photo from the weekend"),
        row("Sara", "سلام، خوبی؟"),
        row("نام بسیار بسیار طولانی یک گروه برای آزمایش", "Привет!"),
    ];
    let options = RenderOptions::docs(ROW_W as u32, (ROW_H * 4.0) as u32, 2.0);
    let frame = render(&context(), &options, |ui| paint(ui, &rows));
    assert!(frame.pixels.iter().any(|pixel| pixel[0] < 0x40));
    if let Some(folder) = std::env::var_os("BIDI_SNAP_DIR") {
        let path = std::path::PathBuf::from(folder).join("rows.png");
        frame.save_png(&path).expect("write the picture");
    }
}

/// The font of the painted text `wanted`.
fn font_of(rows: &[DialogItem], wanted: &str) -> egui::FontFamily {
    let ctx = context();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| paint(ui, rows));
    output.textures_delta.clear();
    let found = output.shapes.iter().find_map(|shape| match &shape.shape {
        Shape::Text(text) if text.galley.text() == wanted => {
            Some(text.galley.job.sections[0].format.font_id.family.clone())
        }
        _ => None,
    });
    found.expect("the text is painted")
}

#[test]
fn the_reason_of_a_restriction_is_in_italics() {
    let reason = "Not available";
    let mut rows = [row("Sara", reason)];
    let plain = font_of(&rows, reason);
    assert_ne!(plain, tg_ui::fonts::family_italic());
    rows[0].last_message_italic = true;
    assert_eq!(font_of(&rows, reason), tg_ui::fonts::family_italic());
    assert_ne!(font_of(&rows, "Sara"), tg_ui::fonts::family_italic());
}
