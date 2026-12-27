//! Arabic, Persian, Hebrew, Hindi, Thai and mixed lines with the free Noto fonts of `tests/fonts`.
//!
//! The pictures are in `tests/snapshots/bidi_*.png`; `UPDATE_SNAPSHOTS=1` writes them again.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::epaint::text::Row;
use egui::text::{CCursor, CharIndex, LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align, Color32, Context, FontData, FontFamily, FontId, Galley, Id, Key, Modifiers, Pos2, Rect,
    Stroke, Vec2, pos2, vec2,
};
use tg_text::{EntityInText, EntityType, TextSelection, TextWithEntities, utf16_len};

use super::{align_rtl_rows, char_range_rects, ends_rtl, is_rtl, needs_own_selection};
use crate::soft_raster::{RenderOptions, RgbaFrame, render};
use crate::style::{TextPalette, TextStyle};
use crate::text::{RichTextOptions, layout_text_with_entities, render_text_with_entities};
use crate::widgets::rich_input::{RichEditState, RichInputPalette, show_rich_text_edit};

const SALAM: &str = "سلام";
const PERSIAN: &str =
    "این یک پیام طولانی است که باید در چند خط شکسته شود (متن ۱۲۳ و 456) و Telegram خوب است.";
const MIXED: &str = "Hello سلام 42 world שלום!";

struct TestColors;

impl crate::theme::Colors for TestColors {
    fn get(&self, name: &str) -> Option<Color32> {
        Some(match name {
            "msgSelectOverlay" | "msgInBgSelected" | "windowBgOver" => {
                Color32::from_rgb(0xC2, 0xDC, 0xF2)
            }
            "windowActiveTextFg" => Color32::from_rgb(0x16, 0x8A, 0xCD),
            _ => Color32::from_gray(0x80),
        })
    }
}

fn test_fonts() -> egui::FontDefinitions {
    let mut defs = crate::fonts::build_tdesktop_font_definitions();
    let fonts: [(&str, &[u8]); 4] = [
        (
            "arabic",
            include_bytes!("../tests/fonts/NotoSansArabic-subset.ttf"),
        ),
        (
            "hebrew",
            include_bytes!("../tests/fonts/NotoSansHebrew-subset.ttf"),
        ),
        (
            "devanagari",
            include_bytes!("../tests/fonts/NotoSansDevanagari-subset.ttf"),
        ),
        (
            "thai",
            include_bytes!("../tests/fonts/NotoSansThai-subset.ttf"),
        ),
    ];
    for (name, bytes) in fonts {
        defs.font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
        for family in defs.families.values_mut() {
            family.push(name.to_owned());
        }
    }
    defs
}

/// For pictures: the first pass, with the font texture, belongs to the renderer.
fn fresh_context() -> Context {
    let ctx = Context::default();
    crate::fonts::register_tdesktop_fonts(&ctx);
    ctx.set_fonts(test_fonts());
    ctx.set_visuals(egui::Visuals::light());
    ctx
}

/// For layout without painting.
fn context() -> Context {
    let ctx = fresh_context();
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
    output.textures_delta.clear();
    ctx
}

fn job(text: &str, width: f32) -> LayoutJob {
    LayoutJob::simple(
        text.to_owned(),
        FontId::proportional(15.0),
        Color32::BLACK,
        width,
    )
}

fn layout(ctx: &Context, text: &str, width: f32) -> Arc<Galley> {
    ctx.fonts_mut(|fonts| fonts.layout_job(job(text, width)))
}

fn first_row(galley: &Galley) -> &Row {
    &galley.rows[0].row
}

fn x_of(galley: &Galley, index: usize) -> f32 {
    galley.pos_from_cursor(CCursor::new(index)).left()
}

fn check_picture(name: &str, frame: &RgbaFrame) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/snapshots")
        .join(format!("bidi_{name}.png"));
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        frame.save_png(&path).expect("write the picture");
        return;
    }
    assert_same_picture(&path, frame);
}

fn assert_same_picture(path: &Path, frame: &RgbaFrame) {
    let stored = image::open(path)
        .unwrap_or_else(|err| panic!("{}: {err}", path.display()))
        .to_rgba8();
    assert_eq!(
        (stored.width() as usize, stored.height() as usize),
        (frame.width, frame.height),
        "{}",
        path.display()
    );
    let different = stored
        .pixels()
        .zip(&frame.pixels)
        .filter(|(a, b)| a.0.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 8))
        .count();
    if different > 0 {
        let actual = std::env::temp_dir().join(path.file_name().unwrap_or_default());
        frame.save_png(&actual).expect("write the picture");
        panic!(
            "{different} pixels differ from {}, see {}",
            path.display(),
            actual.display()
        );
    }
}

fn picture(size: (u32, u32), draw: impl FnMut(&mut egui::Ui)) -> RgbaFrame {
    render(
        &fresh_context(),
        &RenderOptions::docs(size.0, size.1, 2.0),
        draw,
    )
}

fn message(ui: &mut egui::Ui, salt: &str, text: &TextWithEntities, selection: TextSelection) {
    let mut options = RichTextOptions::new(Color32::BLACK, 300.0).selection(selection);
    options.rtl_from_right_edge = true;
    render_text_with_entities(
        ui,
        Id::unique(salt),
        text,
        &TextStyle::default_style(),
        &TextPalette::default_palette(&TestColors),
        &options,
    );
    ui.add_space(6.0);
}

#[test]
fn scripts_picture() {
    let lines = [
        "مرحبا بالعالم، كيف حالك اليوم؟",
        PERSIAN,
        "مُحَمَّد لا إله السلام",
        "שלום עולם 123 (abc) טקסט",
        "नमस्ते दुनिया क्षत्रिय हिन्दी कि",
        "สวัสดีครับ ผู้ใหญ่ที่นี่",
        MIXED,
    ];
    let frame = picture((320, 200), |ui| {
        for line in lines {
            message(
                ui,
                line,
                &TextWithEntities::simple(line),
                TextSelection::default(),
            );
        }
    });
    check_picture("scripts", &frame);
}

fn range_of(text: &str, part: &str) -> (i32, i32) {
    let at = text.find(part).expect("part of the text");
    (utf16_len(&text[..at]) as i32, utf16_len(part) as i32)
}

#[test]
fn formatted_picture() {
    let text = "این متن مهم است و @durov لینک دارد، پنهان، کد 😀 خط";
    // Half of the word is bold: its letters must stay joined over the change of the font.
    let entity = |kind, part| {
        let (offset, length) = range_of(text, part);
        EntityInText::new(kind, offset, length)
    };
    let text = TextWithEntities::with_entities(
        text.to_owned(),
        vec![
            entity(EntityType::Underline, "مه"),
            entity(EntityType::Mention, "@durov"),
            entity(EntityType::Marked, "لینک دارد"),
            entity(EntityType::StrikeOut, "خط"),
        ],
    );
    let selected = TextSelection::new(9, 32);
    let frame = picture((320, 86), |ui| {
        message(ui, "plain", &text, TextSelection::default());
        message(ui, "selected", &text, selected);
    });
    check_picture("formatted", &frame);
}

#[test]
fn field_picture() {
    let mut state = RichEditState::from_text_with_entities(TextWithEntities::simple(format!(
        "{PERSIAN}\nplain line"
    )));
    let ctx = fresh_context();
    let id = Id::unique("field");
    let mut select = true;
    let frame = render(&ctx, &RenderOptions::docs(260, 110, 2.0), |ui| {
        ui.memory_mut(|memory| memory.request_focus(id));
        show_field(ui, id, &mut state);
        if std::mem::take(&mut select) {
            let mut field = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            field
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    CCursor::new(20),
                    CCursor::new(66),
                )));
            field.store(ui.ctx(), id);
        }
    });
    check_picture("field", &frame);
}

fn show_field(
    ui: &mut egui::Ui,
    id: Id,
    state: &mut RichEditState,
) -> egui::text_edit::TextEditOutput {
    let palette = RichInputPalette::from_colors(Color32::BLACK, Color32::BLUE, false);
    let width = ui.available_width();
    show_rich_text_edit(ui, id, state, "", 15.0, width, &palette, false)
}

#[test]
fn letters_are_joined() {
    let ctx = context();
    let joined = layout(&ctx, SALAM, f32::INFINITY);
    let apart: f32 = SALAM
        .chars()
        .map(|c| layout(&ctx, &c.to_string(), f32::INFINITY).size().x)
        .sum();
    assert!(
        joined.size().x < 0.85 * apart,
        "{} is not narrower than {apart}",
        joined.size().x
    );
    // The four letters are the ones asked for, but none has the image it has alone.
    let image = |galley: &Galley, index: usize| first_row(galley).glyphs[index].uv_rect.min;
    for (index, letter) in SALAM.chars().enumerate().take(3) {
        let alone = layout(&ctx, &letter.to_string(), f32::INFINITY);
        assert_eq!(first_row(&joined).glyphs[index].chr, letter);
        assert_ne!(image(&joined, index), image(&alone, 0), "{letter}");
    }
}

#[test]
fn a_change_of_format_inside_a_word_keeps_it_joined() {
    let ctx = context();
    let whole = layout(&ctx, "بیب", f32::INFINITY);
    let mut job = LayoutJob::default();
    for (part, color) in [
        ("ب", Color32::RED),
        ("ی", Color32::BLUE),
        ("ب", Color32::RED),
    ] {
        job.append(
            part,
            0.0,
            TextFormat::simple(FontId::proportional(15.0), color),
        );
    }
    let parts = ctx.fonts_mut(|fonts| fonts.layout_job(job));
    let images = |galley: &Galley| -> Vec<Vec2> {
        let glyphs = &first_row(galley).glyphs;
        glyphs.iter().map(|g| g.uv_rect.size).collect()
    };
    assert_eq!(images(&whole), images(&parts));
}

/// GNU Unifont and old fonts have the letters, but not the rules for joining them.
#[test]
fn letters_are_joined_with_a_font_without_joining_rules() {
    let ctx = Context::default();
    let mut defs = egui::FontDefinitions::empty();
    defs.font_data.insert(
        "plain".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../tests/fonts/DejaVuSans-plain-subset.ttf"
        ))),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        defs.families.insert(family, vec!["plain".to_owned()]);
    }
    ctx.set_fonts(defs);
    // One image for a letter, whatever part of a pixel it starts at.
    let mut visuals = egui::Visuals::light();
    visuals.text_options.subpixel_binning = false;
    ctx.set_visuals(visuals);
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
    output.textures_delta.clear();

    let same = |text: &str, forms: &str| {
        let images = |text: &str| -> Vec<[u16; 2]> {
            let galley = layout(&ctx, text, f32::INFINITY);
            let glyphs = &first_row(&galley).glyphs;
            glyphs.iter().map(|glyph| glyph.uv_rect.min).collect()
        };
        assert_eq!(images(text), images(forms), "{text}");
    };
    // Start, middle and end of a word, letters that join only backwards, and letters alone.
    same("ببب", "\u{FE91}\u{FE92}\u{FE90}");
    same("گپ", "\u{FB94}\u{FB57}");
    same("دور", "\u{FEA9}\u{FEED}\u{FEAD}");
    // A mark does not come between two letters, the zero-width non-joiner does.
    let galley = layout(&ctx, "بَب", f32::INFINITY);
    let forms = layout(&ctx, "\u{FE91}\u{FE90}", f32::INFINITY);
    let image = |galley: &Galley, index: usize| first_row(galley).glyphs[index].uv_rect.min;
    assert_eq!(image(&galley, 0), image(&forms, 0));
    assert_eq!(image(&galley, 2), image(&forms, 1));
    let apart = layout(&ctx, "ب\u{200C}ب", f32::INFINITY);
    let alone = layout(&ctx, "\u{FE8F}", f32::INFINITY);
    assert_eq!(image(&apart, 0), image(&alone, 0));
}

#[test]
fn rows_start_on_the_right_only_in_right_to_left_paragraphs() {
    let ctx = context();
    let galley = layout(&ctx, "سلام\nA long enough Latin line\nשלום", 500.0);
    let rtl: Vec<bool> = galley.rows.iter().map(|row| row.row.rtl).collect();
    assert_eq!(rtl, [true, false, true]);
    assert_eq!(galley.rows[1].pos.x, 0.0);
    for row in [0, 2] {
        assert!((galley.rows[row].rect().right() - galley.rect.right()).abs() <= 1.0);
    }

    let wide = align_rtl_rows(Arc::clone(&galley), 400.0);
    assert_eq!(wide.size().x, 400.0);
    assert!((wide.rows[0].rect().right() - 400.0).abs() <= 1.0);
    assert_eq!(wide.rows[1].pos.x, 0.0);

    let latin = layout(&ctx, "Latin", 500.0);
    assert!(Arc::ptr_eq(
        &latin,
        &align_rtl_rows(Arc::clone(&latin), 400.0)
    ));
}

#[test]
fn latin_and_cyrillic_take_the_layout_of_upstream() {
    let ctx = context();
    for text in [
        "Hello, wörld",
        "Привет, мир — «да»",
        "Γειά 😀 日本語",
        "Հայերեն",
    ] {
        assert!(!first_row(&layout(&ctx, text, 100.0)).complex, "{text}");
        assert!(!needs_own_selection(text), "{text}");
    }
}

#[test]
fn numbers_and_latin_words_keep_their_own_order() {
    let ctx = context();
    // Shown from left to right: "456 abc" and then the Hebrew word.
    let text = "שלום abc 456";
    let galley = layout(&ctx, text, f32::INFINITY);
    let glyphs = &first_row(&galley).glyphs;
    let x = |c: char| glyphs.iter().find(|g| g.chr == c).expect("glyph").pos.x;
    assert!(x('a') < x('b') && x('b') < x('c'));
    assert!(x('4') < x('5') && x('5') < x('6'));
    assert!(x('ש') > x('ל') && x('ל') > x('ם'));
    assert!(x('c') < x('4') && x('6') < x('ם'));
}

#[test]
fn the_cursor_stands_where_the_next_letter_starts() {
    let ctx = context();
    let galley = layout(&ctx, "שלום", f32::INFINITY);
    let width = galley.size().x;
    assert!((x_of(&galley, 0) - width).abs() <= 1.0);
    assert!(x_of(&galley, 4).abs() <= 1.0);
    let places: Vec<f32> = (0..=4).map(|i| x_of(&galley, i)).collect();
    assert!(
        places.windows(2).all(|pair| pair[1] < pair[0]),
        "{places:?}"
    );

    // Lam and alef melt into one sign, with a place for the cursor in it.
    let ligature = layout(&ctx, SALAM, f32::INFINITY);
    let places: Vec<f32> = (0..=4).map(|i| x_of(&ligature, i)).collect();
    assert!(
        places.windows(2).all(|pair| pair[1] < pair[0]),
        "{places:?}"
    );
}

#[test]
fn a_click_finds_the_place_the_cursor_is_drawn_at() {
    let ctx = context();
    for text in ["שלום", SALAM, "नमस्ते", "ผู้ใหญ่"] {
        let galley = layout(&ctx, text, f32::INFINITY);
        let mut cursor = galley.begin();
        loop {
            let place = galley.pos_from_cursor(cursor).center().to_vec2();
            assert_eq!(galley.cursor_from_pos(place).index, cursor.index, "{text}");
            let next = if first_row(&galley).rtl {
                galley.cursor_left_one_character(&cursor)
            } else {
                galley.cursor_right_one_character(&cursor)
            };
            if next.index == cursor.index {
                break;
            }
            cursor = next;
        }
        assert_eq!(cursor.index.0, text.chars().count(), "{text}");
    }
}

#[test]
fn the_cursor_does_not_stop_between_a_letter_and_its_mark() {
    let ctx = context();
    let galley = layout(&ctx, "بَت", f32::INFINITY);
    let one = galley.cursor_left_one_character(&galley.begin());
    assert_eq!(one.index, CharIndex(2));
    assert_eq!(galley.cursor_right_one_character(&one).index, CharIndex(0));
}

#[test]
fn a_selection_in_mixed_text_has_a_piece_for_each_direction() {
    let ctx = context();
    let text = "abc שלום def";
    let galley = layout(&ctx, text, f32::INFINITY);
    let rects = |from, to| char_range_rects(&galley, Pos2::ZERO, from, to);
    assert_eq!(rects(0, 12).len(), 1, "all of it is one piece");
    // "bc " and the first two letters of the Hebrew word, which are at its right end.
    let torn = rects(1, 6);
    assert_eq!(torn.len(), 2, "{torn:?}");
    assert!(torn[0].right() < torn[1].left());
    assert!(rects(4, 4).is_empty());
    assert!(rects(50, 60).is_empty());
}

#[test]
fn links_are_hit_where_they_are_painted() {
    let ctx = context();
    let text = "سلام @durov خوبی";
    let (offset, length) = range_of(text, "@durov");
    let source = TextWithEntities::with_entities(
        text.to_owned(),
        vec![EntityInText::new(EntityType::Mention, offset, length)],
    );
    let laid = layout_text_with_entities(
        &ctx,
        &source,
        &TextStyle::default_style(),
        &TextPalette::default_palette(&TestColors),
        &RichTextOptions::new(Color32::BLACK, 300.0),
    );
    assert_eq!(laid.link_regions.len(), 1);
    let rect = laid.link_regions[0].rect;
    let at = |pos| laid.hit_test(pos).link_index;
    assert_eq!(at(rect.center()), Some(0));
    assert_eq!(at(pos2(rect.left() - 5.0, rect.center().y)), None);
    assert_eq!(at(pos2(rect.right() + 5.0, rect.center().y)), None);
}

#[test]
fn the_first_letter_decides_the_direction() {
    assert!(is_rtl("سلام Telegram"));
    assert!(is_rtl("123 שלום"));
    assert!(is_rtl("...\nسلام"));
    assert!(!is_rtl("Telegram سلام"));
    assert!(!is_rtl("123"));
    assert!(!is_rtl(""));
    assert!(ends_rtl("Hello\nسلام\n"));
    assert!(!ends_rtl("سلام\nHello"));
}

struct Field {
    ctx: Context,
    state: RichEditState,
    time: f64,
}

impl Field {
    fn new(text: &str) -> Self {
        let mut field = Self {
            ctx: context(),
            state: RichEditState::from_text_with_entities(TextWithEntities::simple(text)),
            time: 0.0,
        };
        field.frame(Vec::new());
        field.frame(Vec::new());
        field
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::text_edit::TextEditOutput {
        self.time += 1.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 200.0))),
            time: Some(self.time),
            events,
            ..egui::RawInput::default()
        };
        let id = Id::unique("field");
        let mut out = None;
        let mut output = self.ctx.run_ui(input, |ui| {
            ui.memory_mut(|memory| memory.request_focus(id));
            out = Some(show_field(ui, id, &mut self.state));
        });
        output.textures_delta.clear();
        out.expect("shown")
    }

    fn press(&mut self, key: Key, modifiers: Modifiers) {
        let event = |pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.frame(vec![event(true), event(false)]);
    }

    fn cursor(&self) -> usize {
        self.state.cursor_char
    }
}

#[test]
fn keys_in_a_right_to_left_field() {
    let mut field = Field::new("سلام دنیا");
    assert_eq!(field.cursor(), 9, "at the end, which is on the left");
    field.press(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(field.cursor(), 8);
    field.press(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(field.cursor(), 9);
    field.press(Key::ArrowRight, Modifiers::CTRL);
    assert_eq!(
        field.cursor(),
        5,
        "one word to the right is the word before"
    );
    field.press(Key::Home, Modifiers::NONE);
    assert_eq!(field.cursor(), 0);
    field.press(Key::ArrowLeft, Modifiers::SHIFT);
    assert_eq!(field.state.normalized_selection(), (0, 1));
}

#[test]
fn backspace_takes_one_of_two_joined_letters() {
    let mut field = Field::new("سلا");
    field.press(Key::Backspace, Modifiers::NONE);
    assert_eq!(field.state.text, "سل");
    field.press(Key::Backspace, Modifiers::NONE);
    assert_eq!(field.state.text, "س");
}

#[test]
fn a_click_in_the_field_puts_the_cursor_under_the_pointer() {
    let mut field = Field::new("שלום");
    let out = field.frame(Vec::new());
    let place = out.galley_pos + vec2(x_of(&out.galley, 1) + 1.0, 8.0);
    let button = |pressed| egui::Event::PointerButton {
        pos: place,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    field.frame(vec![egui::Event::PointerMoved(place)]);
    field.frame(vec![button(true)]);
    field.frame(vec![button(false)]);
    assert_eq!(field.cursor(), 1);
}

#[test]
fn a_cut_line_ends_with_the_ellipsis_on_the_left() {
    let ctx = context();
    let mut cut = job(PERSIAN, 120.0);
    cut.wrap = TextWrapping::truncate_at_width(120.0);
    let galley = ctx.fonts_mut(|fonts| fonts.layout_job(cut));
    assert!(galley.elided);
    let glyphs = &first_row(&galley).glyphs;
    let dots = glyphs.last().expect("a glyph");
    assert_eq!(dots.chr, '…');
    assert!(glyphs.iter().all(|glyph| dots.pos.x <= glyph.pos.x));
    assert!(galley.size().x <= 120.0);
}

/// xorshift: the same texts on every run.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }
}

/// Everything the layout promises, for one text.
fn check_layout(ctx: &Context, job: LayoutJob, random: &mut Random) {
    let text = job.text.clone();
    let galley = ctx.fonts_mut(|fonts| fonts.layout_job(job));
    let chars: Vec<char> = text.chars().collect();

    let mut at = 0;
    for (i, placed) in galley.rows.iter().enumerate() {
        let glyphs = &placed.row.glyphs;
        let cut = usize::from(galley.elided && i + 1 == galley.rows.len());
        if placed.row.complex {
            for glyph in &glyphs[..glyphs.len().saturating_sub(cut)] {
                assert_eq!(Some(&glyph.chr), chars.get(at), "{text:?}");
                at += 1;
            }
            at += cut + usize::from(placed.ends_with_newline);
        } else {
            at += glyphs.len() + usize::from(placed.ends_with_newline);
        }
        assert!(placed.row.size.x.is_finite() && placed.pos.x.is_finite());
        for glyph in glyphs {
            assert!(glyph.pos.x.is_finite() && glyph.pos.y.is_finite());
        }
    }

    if galley.rows.is_empty() {
        return; // `max_rows` is zero: no text and no cursor.
    }
    for _ in 0..4 {
        let place = vec2(
            random.below(400) as f32 - 50.0,
            random.below(200) as f32 - 20.0,
        );
        let cursor = galley.cursor_from_pos(place);
        assert!(cursor.index <= galley.end().index, "{text:?}");
        let _ = galley.pos_from_cursor(cursor);
        for moved in [
            galley.cursor_left_one_character(&cursor),
            galley.cursor_right_one_character(&cursor),
            galley.cursor_up_one_row(&cursor, None).0,
            galley.cursor_down_one_row(&cursor, None).0,
            galley.cursor_begin_of_row(&cursor),
            galley.cursor_end_of_row(&cursor),
        ] {
            assert!(moved.index <= galley.end().index, "{text:?}");
        }
        let (from, to) = (random.below(chars.len() + 3), random.below(chars.len() + 3));
        for rect in char_range_rects(&galley, Pos2::ZERO, from, to) {
            assert!(rect.is_finite(), "{text:?}");
        }
    }

    // Arrow keys get from one end to the other: no place they are stuck at.
    if !galley.elided {
        let mut cursor = galley.begin();
        for _ in 0..2 * chars.len() + 2 {
            let at = galley.layout_from_cursor(cursor);
            cursor = if galley.rows[at.row].row.rtl {
                galley.cursor_left_one_character(&cursor)
            } else {
                galley.cursor_right_one_character(&cursor)
            };
        }
        assert_eq!(cursor.index, galley.end().index, "{text:?}");
    }
    let _ = align_rtl_rows(galley, random.below(500) as f32);
}

#[test]
fn random_text_never_panics() {
    const PIECES: [&str; 60] = [
        "س",
        "لا",
        "م",
        "ی",
        "ک",
        "َ",
        "ّ",
        "؟",
        "۱۲",
        "٣",
        "שׁ",
        "ל",
        "ם",
        "क",
        "्",
        "ष",
        "ि",
        "े",
        "ก",
        "ำ",
        "่",
        "ู",
        "a",
        "Bc",
        "ж",
        "12",
        " ",
        "  ",
        "\n",
        "\t",
        "(",
        ")",
        "-",
        "😀",
        "👨\u{200D}👩\u{200D}👧",
        "\u{200C}",
        "\u{200D}",
        "\u{200F}",
        "\u{202E}",
        "\u{2067}",
        "\u{2068}",
        "\u{2069}",
        "\u{202A}",
        "\u{202B}",
        "\u{202C}",
        "\u{061C}",
        "\u{301}",
        "\u{FE0F}",
        "\u{E0067}",
        "\u{AD}",
        "\u{A0}",
        "\r",
        "\u{85}",
        "\u{1C}",
        "\u{2028}",
        "\u{2029}",
        "\u{FEFF}",
        "\u{0378}",
        "🇺",
        "🏽",
    ];
    let ctx = context();
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let families = [
        FontFamily::Proportional,
        crate::fonts::family_semibold(),
        FontFamily::Monospace,
    ];
    for _ in 0..1500 {
        let mut job = LayoutJob::default();
        for _ in 0..random.below(5) {
            let mut text = String::new();
            for _ in 0..random.below(9) {
                if random.below(12) == 0 {
                    // Any char at all.
                    text.extend(char::from_u32(random.below(0x1_1000) as u32));
                } else {
                    text.push_str(PIECES[random.below(PIECES.len())]);
                }
            }
            let mut format = TextFormat::simple(
                FontId::new(
                    10.0 + random.below(12) as f32,
                    families[random.below(3)].clone(),
                ),
                Color32::BLACK,
            );
            if random.below(3) == 0 {
                format.underline = Stroke::new(1.0, Color32::RED);
                format.background = Color32::YELLOW;
            }
            if random.below(6) == 0 {
                format.extra_letter_spacing = 1.5;
            }
            let space = [0.0, 0.0, 7.0][random.below(3)];
            job.append(&text, space, format);
        }
        job.wrap.max_width = [f32::INFINITY, 0.0, 15.0, 60.0, 200.0][random.below(5)];
        job.wrap.max_rows = [usize::MAX, usize::MAX, 0, 1, 2][random.below(5)];
        job.wrap.break_anywhere = random.below(3) == 0;
        job.break_on_newline = random.below(8) != 0;
        job.halign = [Align::Min, Align::Min, Align::Center, Align::Max][random.below(4)];
        job.justify = random.below(6) == 0;
        check_layout(&ctx, job, &mut random);
    }
}

#[test]
fn a_missing_font_does_not_break_the_layout() {
    let ctx = Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
    output.textures_delta.clear();
    let mut random = Random(7);
    for text in [PERSIAN, MIXED, "नमस्ते", "ผู้ใหญ่"] {
        check_layout(&ctx, job(text, 90.0), &mut random);
    }
}

/// A font shows a lone mark on a dotted circle: two images for one char. The chars after it keep their numbers.
#[test]
fn a_lone_mark_does_not_shift_the_chars_after_it() {
    let ctx = context();
    let mut code = job("\u{301}abc", f32::INFINITY);
    code.sections[0].format.font_id.family = FontFamily::Monospace;
    let galley = ctx.fonts_mut(|fonts| fonts.layout_job(code));
    let chars: String = first_row(&galley).glyphs.iter().map(|g| g.chr).collect();
    assert_eq!(chars, "\u{301}abc");
    assert_eq!(galley.end().index, CharIndex(4));
}

/// egui sets this space for a label that goes on in a line with other widgets.
#[test]
fn the_space_in_front_of_a_text_counts_for_its_first_row_only() {
    let ctx = context();
    for text in ["a bbbbbbbbb ccccccccc", "\u{200F}שׁש", "ש שׁשׁשׁשׁשׁ ש"] {
        let mut job = LayoutJob::default();
        let format = TextFormat::simple(FontId::proportional(15.0), Color32::BLACK);
        job.append(text, 7.0, format);
        job.wrap.max_width = 20.0;
        check_layout(&ctx, job.clone(), &mut Random(1));
        let galley = ctx.fonts_mut(|fonts| fonts.layout_job(job));
        for placed in &galley.rows[1..] {
            assert!(!placed.row.glyphs.is_empty(), "{text}");
            assert!(
                placed.row.glyphs.iter().all(|glyph| glyph.pos.x >= 0.0),
                "{text}"
            );
        }
        let mut cursor = galley.end();
        for _ in text.chars() {
            let row = galley.layout_from_cursor(cursor).row;
            cursor = if galley.rows[row].row.rtl {
                galley.cursor_right_one_character(&cursor)
            } else {
                galley.cursor_left_one_character(&cursor)
            };
        }
        assert_eq!(cursor.index, CharIndex(0), "{text}");
    }
}

/// The space in front of a paragraph can leave its first row empty.
#[test]
fn the_arrow_keys_pass_an_empty_row() {
    let ctx = context();
    let format = TextFormat::simple(FontId::proportional(15.0), Color32::BLACK);
    let mut job = LayoutJob::default();
    job.append("ab\n", 0.0, format.clone());
    job.append("ששש", 7.0, format);
    job.wrap.max_width = 20.0;
    let galley = ctx.fonts_mut(|fonts| fonts.layout_job(job));
    let empty = galley.rows.iter().any(|row| row.row.glyphs.is_empty());
    assert!(empty, "the case this test is about");
    let mut places = vec![];
    let mut cursor = galley.end();
    for _ in 0..6 {
        let row = galley.layout_from_cursor(cursor).row;
        cursor = if galley.rows[row].row.rtl {
            galley.cursor_right_one_character(&cursor)
        } else {
            galley.cursor_left_one_character(&cursor)
        };
        places.push(usize::from(cursor.index));
    }
    assert_eq!(places, [5, 4, 3, 2, 1, 0]);
}

/// `QTextCursor::deleteChar`: Delete takes what the cursor steps over, Backspace one char.
#[test]
fn delete_takes_the_letter_with_its_marks() {
    let mut field = Field::new("בָּא");
    field.press(Key::Home, Modifiers::NONE);
    field.press(Key::Delete, Modifiers::NONE);
    assert_eq!(field.state.text, "א");

    let mut field = Field::new("👨\u{200D}👩\u{200D}👧!");
    field.press(Key::Home, Modifiers::NONE);
    field.press(Key::Delete, Modifiers::NONE);
    assert_eq!(field.state.text, "!");
    field.press(Key::Delete, Modifiers::NONE);
    assert_eq!(field.state.text, "");
}

/// Long lines of what turns up in no honest message: marks, direction characters, brackets, line separators.
#[test]
fn long_hostile_lines_are_laid_out() {
    let ctx = context();
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    for part in [
        "\u{64E}",
        "\u{202E}",
        "\u{202B}\u{202C}",
        "\u{2067}",
        "\u{2067}a\u{2069}ב",
        "ב()",
        "(ב",
        "ב\u{200D}",
        "ב🇺🇦",
        "aב",
        "ב\u{2029}",
        "ב\t",
        "क्",
        "ב\u{0378}",
        "\u{E0067}",
        "\u{FE0F}",
    ] {
        let text = format!("ב{}", part.repeat(4096 / part.chars().count()));
        check_layout(&ctx, job(&text, 300.0), &mut random);
    }
}
