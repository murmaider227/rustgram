//! Bridge between `tg-text` (`TextWithEntities`, markdown parsing) and `tg-ui` (`RichText`, egui layout).
//!
//! Port origin: `Telegram/lib_ui/ui/text/text.cpp` and `Telegram/SourceFiles/ui/text/text_utilities.cpp`.

use egui::{Color32, Galley, Pos2, Rect, Ui};
use tg_text::{EntityType, TextWithEntities, parse_entities, parse_markdown, utf16_to_utf8_offset};
use tg_ui::stand_in::{FontSpec, LinkUnderline, TextPalette, TextStyle};
use tg_ui::text::{RichText, TextEntityKind, build_layout_job};

/// Converts `tg_text::TextWithEntities` (UTF-16 offsets) into `tg_ui::text::RichText` (UTF-8 byte spans).
#[must_use]
pub fn entities_to_rich_text(source: &TextWithEntities) -> RichText {
    let mut rich = RichText::plain(source.text.clone());
    let text_u16_len = source.utf16_len();

    for entity in &source.entities {
        if !entity.valid_for_text(text_u16_len) {
            continue;
        }
        let Some(range) = tg_ui::entity_bounds::entity_utf16_range(entity, text_u16_len) else {
            continue;
        };
        let Some(start) = utf16_to_utf8_offset(&source.text, range.start) else {
            continue;
        };
        let Some(end) = utf16_to_utf8_offset(&source.text, range.end) else {
            continue;
        };
        if end <= start {
            continue;
        }
        let slice = &source.text[start..end];
        // Hashtags, cashtags, bot commands and name mentions share their click target with the
        // block renderer (`tg_ui::entity_link`); the history widget handles them.
        if let Some(target) =
            tg_ui::entity_link::entity_link_target(entity.entity_type(), entity.data(), slice)
        {
            rich.add_span(start, end, TextEntityKind::Link(target));
            continue;
        }
        let kind = match entity.entity_type() {
            EntityType::Bold | EntityType::Semibold => TextEntityKind::Bold,
            EntityType::Italic => TextEntityKind::Italic,
            EntityType::Underline => TextEntityKind::Underline,
            EntityType::StrikeOut => TextEntityKind::Strikethrough,
            EntityType::Code | EntityType::Pre => TextEntityKind::Monospace,
            EntityType::Spoiler => TextEntityKind::Spoiler,
            EntityType::CustomUrl => TextEntityKind::Link(entity.data().to_owned()),
            EntityType::Url => {
                let target = if slice.contains("://") {
                    slice.to_owned()
                } else {
                    format!("https://{slice}")
                };
                TextEntityKind::Link(target)
            }
            EntityType::Mention => {
                let handle = slice.trim_start_matches('@');
                TextEntityKind::Link(format!("tg://resolve?domain={handle}"))
            }
            EntityType::MentionName => TextEntityKind::Link(entity.data().to_owned()),
            EntityType::TonAddress => TextEntityKind::Link(slice.to_owned()),
            EntityType::MediaTimestamp => {
                TextEntityKind::Link(tg_ui::text::timestamp_target(entity, slice).to_owned())
            }
            EntityType::Email => TextEntityKind::Link(format!("mailto:{slice}")),
            EntityType::Phone => TextEntityKind::Link(format!("tel:{slice}")),
            EntityType::BankCard => TextEntityKind::Link(format!("bankcard:{slice}")),
            EntityType::Blockquote => TextEntityKind::Italic,
            _ => continue,
        };
        rich.add_span(start, end, kind);
    }

    rich
}

/// Parses raw compose input with Telegram Markdown (`**bold**`, `__italic__`, `` `code` ``,
/// `~~strike~~`, `||spoiler||`, `[text](url)`) plus auto-detected links, mentions, hashtags,
/// and bot commands via `tg-text`.
#[must_use]
pub fn parse_compose_markdown(raw: &str) -> TextWithEntities {
    let parsed = parse_markdown(raw);
    let mut with_links = parsed.clone();
    let auto = parse_entities(
        &parsed.text,
        tg_text::TextParseFlags::LINKS
            | tg_text::TextParseFlags::MENTIONS
            | tg_text::TextParseFlags::HASHTAGS
            | tg_text::TextParseFlags::BOT_COMMANDS,
    );
    with_links.entities.extend(auto.entities);
    with_links.sort_entities();
    with_links
}

/// Message body [`TextStyle`]: tdesktop's `historyTextStyle` (`defaultTextStyle`, `msgFont` =
/// `normalFont` = Open Sans 13px, `lineHeight: 0` so lines are `normalFont->height` = 18px,
/// the same metric `tg_history::FontMetrics::normal` lays the bubble out with).
#[must_use]
pub fn message_text_style() -> TextStyle {
    TextStyle {
        font: FontSpec::regular(13.0),
        line_height: 18.0,
        link_underline: LinkUnderline::Active,
    }
}

/// The width of a space, rounded up.
const SPACE_WIDTH: i32 = 4;

/// The width a text is wrapped at in the room `inner` its bubble gives it. The painter counts the
/// space a line was broken at, tdesktop does not (nor does the bubble that shrank to its lines):
/// without room for it the last word of the widest line would go to the next one.
#[must_use]
pub fn painted_wrap(text: &TextWithEntities, inner: i32) -> i32 {
    let widest = tg_history::consts::MSG_MAX_WIDTH - tg_history::consts::MSG_PADDING.horizontal();
    if inner >= widest || tg_ui::bidi::needs_own_selection(&text.text) {
        // Lines of right-to-left text are placed from the right edge of this width.
        return inner;
    }
    (inner + SPACE_WIDTH).min(widest)
}

/// Measures a [`TextWithEntities`] string's `(single_line_width, wrapped_height, longest_wrapped_line_width)`
/// at `max_wrap_width` using `egui::Painter` layout.
#[must_use]
pub fn measure_rich_text(
    ui: &Ui,
    source: &TextWithEntities,
    palette: &TextPalette,
    base_color: Color32,
    max_wrap_width: f32,
) -> (i32, i32, i32) {
    if source.text.is_empty() {
        return (0, 0, 0);
    }
    let rich = entities_to_rich_text(source);
    let style = message_text_style();

    let single_job = build_layout_job(
        &rich,
        &style,
        palette,
        base_color,
        f32::INFINITY,
        None,
        true,
    );
    let single_galley = ui.painter().layout_job(single_job);
    let single_w = single_galley.size().x.ceil() as i32;

    let wrap_job = build_layout_job(
        &rich,
        &style,
        palette,
        base_color,
        max_wrap_width.max(40.0),
        None,
        true,
    );
    let wrap_galley = ui.painter().layout_job(wrap_job);
    let wrapped_h = wrap_galley.size().y.ceil() as i32;
    let real_w = wrap_galley.rows.iter().map(row_text_width).max();
    let real_w = real_w.unwrap_or_default();

    (single_w, wrapped_h, real_w)
}

/// Width of a wrapped line without the space it was broken at: that takes no room in a bubble
/// (`Ui::Text::String::countDimensions`).
fn row_text_width(row: &egui::epaint::text::PlacedRow) -> i32 {
    if row
        .glyphs
        .last()
        .is_none_or(|last| !last.chr.is_whitespace())
    {
        return row.size.x.ceil() as i32;
    }
    let mut visible = row.glyphs.iter().rev().filter(|g| !g.chr.is_whitespace());
    visible.next().map_or(0, |last| last.max_x().ceil() as i32)
}

/// Fast headless heuristic text measurement for off-screen height estimation and unit tests.
#[must_use]
pub fn estimate_text_metrics(text: &str, max_width: i32) -> (i32, i32) {
    if text.is_empty() {
        return (0, 0);
    }
    const AVG_CHAR_W: i32 = 7;
    const LINE_H: i32 = 19;
    let wrap_w = max_width.max(60);
    let mut max_line_w = 0;
    let mut total_lines = 0;
    for line in text.split('\n') {
        let line_w = (line.chars().count() as i32 * AVG_CHAR_W).max(AVG_CHAR_W);
        max_line_w = max_line_w.max(line_w);
        let wrapped = (line_w + wrap_w - 1) / wrap_w;
        total_lines += wrapped.max(1);
    }
    (max_line_w, total_lines * LINE_H)
}

/// Converts a screen pointer position over a rendered [`Galley`] into a character index
/// for drag-selection (`FlatSelectionEndpoint`).
#[must_use]
pub fn pointer_to_char_index(galley: &Galley, origin: Pos2, pointer: Pos2) -> (u16, bool) {
    let rel = pointer - origin;
    let cursor = galley.cursor_from_pos(rel);
    let idx = cursor.index.0.min(u16::MAX as usize) as u16;
    (idx, false)
}

/// UTF-16 offset of the char at `char_index` in `text`; past the end gives the text's length.
/// The list keeps text selections in chars, the block text widget hit-tests in UTF-16.
#[must_use]
pub fn char_to_utf16(text: &str, char_index: usize) -> usize {
    text.chars().take(char_index).map(char::len_utf16).sum()
}

/// The char index at UTF-16 `offset` in `text`, saturated to `u16` like
/// [`pointer_to_char_index`]. An offset inside a surrogate pair gives the char after it.
#[must_use]
pub fn utf16_to_char(text: &str, offset: usize) -> u16 {
    let mut units = 0usize;
    let mut chars = 0usize;
    for ch in text.chars() {
        if units >= offset {
            break;
        }
        units += ch.len_utf16();
        chars += 1;
    }
    chars.min(usize::from(u16::MAX)) as u16
}

/// Extracts a character-indexed slice `[from..to)` from `text` safely.
#[must_use]
pub fn slice_by_char_range(text: &str, from: u16, to: u16) -> String {
    let start = usize::from(from);
    let end = usize::from(to);
    if end <= start {
        return String::new();
    }
    text.chars().skip(start).take(end - start).collect()
}

/// Computes per-row selection highlight rectangles for char range `[from_char..to_char)` inside `galley`.
#[must_use]
pub fn char_range_rects(
    galley: &Galley,
    origin: Pos2,
    from_char: usize,
    to_char: usize,
) -> Vec<Rect> {
    tg_ui::bidi::char_range_rects(galley, origin, from_char, to_char)
}
