//! "Choose font family": the installed fonts with a search and a preview.
//!
//! Port of `Telegram/SourceFiles/ui/boxes/choose_font_box.cpp`.

use std::sync::{Arc, OnceLock};

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align, Align2, Color32, Context, CornerRadius, CursorIcon, FontId, Key, Modifiers, Painter,
    Pos2, Rect, Sense, Ui, Vec2, WidgetInfo,
};
use tg_lang::tr;
use tg_text::prepare_search_words;
use tg_ui::icons::paint_style_icon;
use tg_ui::stand_in::{Colors, RadioStyle};
use tg_ui::tg_style::st;
use tg_ui::theme::ColorsResolver;
use tg_ui::widgets::checkbox::paint_radio_view;
use tg_ui::widgets::input_field::focus_on_open;

use super::boxes::{BoxButton, Pressed, SettingsBox, confirm_box};
use super::system_fonts::{SYSTEM_FONT_TAG, SampleFonts, SystemFonts, sample_family};
use super::widgets::multi_select_search;

/// `kMinTextWidth` of the preview.
const MIN_TEXT_WIDTH: f32 = 120.0;
/// `kDefaultOutline1Opacity` and `kDefaultBgOpacity`.
const OUTLINE_OPACITY: f32 = 0.9;
const QUOTE_OPACITY: f32 = 0.12;

/// The name of a font in the settings (`SetupThemeSettings`).
#[must_use]
pub fn font_label(family: &str) -> String {
    match family {
        "" => tr::lng_font_default(),
        SYSTEM_FONT_TAG => tr::lng_font_system(),
        family => family.to_owned(),
    }
}

#[derive(Debug, Clone)]
struct Row {
    /// What `customFontFamily` stores.
    id: String,
    text: String,
    keywords: Vec<String>,
}

/// `Selector::FullList`: "Default", "System font", the present one, then the others by name.
fn full_list(fonts: &SystemFonts, now: &str) -> Vec<Row> {
    let row = |id: &str| {
        let text = font_label(id);
        Row {
            keywords: prepare_search_words(&text),
            id: id.to_owned(),
            text,
        }
    };
    let mut rows = vec![row(""), row(SYSTEM_FONT_TAG)];
    if !now.is_empty() && now != SYSTEM_FONT_TAG {
        rows.push(row(now));
    }
    let mut others: Vec<String> = fonts.families().into_iter().collect();
    others.retain(|family| family != now);
    others.sort_by_cached_key(|family| tg_text::remove_accents(family).to_lowercase());
    rows.extend(others.iter().map(|family| row(family)));
    rows
}

/// What somebody did with the box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontBoxEvent {
    /// It is still open.
    Open,
    /// It closed and nothing changed.
    Closed,
    /// "Restart" was pressed: this font is to be saved.
    Restart(String),
}

/// The box while it is open.
#[derive(Debug, Clone)]
pub struct FontBox {
    /// Read on a thread of its own.
    fonts: Arc<OnceLock<Arc<SystemFonts>>>,
    rows: Vec<Row>,
    now: String,
    chosen: String,
    query: String,
    filtered: String,
    shown: Vec<usize>,
    selected: Option<usize>,
    by_keyboard: bool,
    /// The chosen row goes to the middle of the list (`initScroll`).
    scroll_to_chosen: bool,
    asks_restart: bool,
}

impl FontBox {
    /// Opens it with the present font.
    #[must_use]
    pub fn open(ctx: &Context, now: &str) -> Self {
        let state = Self::new(now);
        let slot = Arc::clone(&state.fonts);
        let ctx = ctx.clone();
        let read = move || {
            let _ = slot.set(Arc::new(SystemFonts::load()));
            ctx.request_repaint();
        };
        let spawned = std::thread::Builder::new()
            .name("tg-font-list".to_owned())
            .spawn(read);
        if let Err(err) = spawned {
            tracing::warn!(%err, "the installed fonts are not read");
        }
        state
    }

    /// With exactly these fonts.
    #[must_use]
    pub fn with_fonts(fonts: SystemFonts, now: &str) -> Self {
        let state = Self::new(now);
        let _ = state.fonts.set(Arc::new(fonts));
        state
    }

    fn new(now: &str) -> Self {
        Self {
            fonts: Arc::default(),
            rows: Vec::new(),
            now: now.to_owned(),
            chosen: now.to_owned(),
            query: String::new(),
            filtered: String::new(),
            shown: Vec::new(),
            selected: None,
            by_keyboard: false,
            scroll_to_chosen: true,
            asks_restart: false,
        }
    }

    /// Draws the box and the question about the restart.
    pub fn show(&mut self, ctx: &Context, colors: &dyn Colors) -> FontBoxEvent {
        if self.rows.is_empty()
            && let Some(fonts) = self.fonts.get()
        {
            SampleFonts::install(ctx, fonts);
            self.rows = full_list(fonts, &self.now);
            self.shown = (0..self.rows.len()).collect();
        }
        let mut keys = Vec::new();
        let mut query = std::mem::take(&mut self.query);
        let family = self.chosen.clone();
        let pressed = SettingsBox::new("choose_font", tr::lng_font_box_title())
            .narrow()
            .content_height(st::box_max_list_height.scaled() as f32)
            .enter_is_for_body()
            .button(BoxButton::new(tr::lng_settings_save()))
            .button(BoxButton::new(tr::lng_cancel()))
            .show(
                ctx,
                colors,
                |ui| {
                    // Before the field: they move in the list and not in what is typed.
                    keys = take_keys(ctx);
                    paint_preview(ui, &family, colors);
                    let hint = tr::lng_participant_filter();
                    let style = &st::default_multi_select;
                    let id = "font_filter";
                    let field = multi_select_search(ui, id, &mut query, &hint, style, colors);
                    focus_on_open(ui, &field);
                },
                |ui| self.show_rows(ui, colors),
            );
        self.query = query;
        self.apply_filter();
        for key in keys {
            self.press(key);
            ctx.request_repaint();
        }
        match pressed {
            Pressed::Button(0) if self.chosen != self.now => self.asks_restart = true,
            Pressed::Nothing => {}
            _ if self.asks_restart => {}
            _ => return FontBoxEvent::Closed,
        }
        if self.asks_restart {
            let text = tr::lng_settings_need_restart();
            let button = BoxButton::new(tr::lng_settings_restart_now());
            let pressed = confirm_box(ctx, "font_restart", "", &text, button, |_| {}, colors);
            if pressed == Pressed::Button(0) {
                return FontBoxEvent::Restart(self.chosen.clone());
            }
            self.asks_restart = !pressed.closes(1);
        }
        FontBoxEvent::Open
    }

    /// `Selector::applyFilter`: every word begins one of the words of the name.
    fn apply_filter(&mut self) {
        if self.filtered == self.query {
            return;
        }
        self.filtered.clone_from(&self.query);
        self.selected = None;
        let words = prepare_search_words(&self.query);
        let fits = |row: &Row| {
            let begins = |word: &String| row.keywords.iter().any(|key| key.starts_with(word));
            words.iter().all(begins)
        };
        self.shown = (0..self.rows.len())
            .filter(|&index| fits(&self.rows[index]))
            .collect();
    }

    fn choose(&mut self, row: usize) {
        let Some(row) = self.rows.get(row) else {
            return;
        };
        self.chosen.clone_from(&row.id);
        self.query.clear();
        self.apply_filter();
        self.scroll_to_chosen = true;
    }

    /// `Selector::selectSkip` and the submit of the filter.
    fn press(&mut self, key: Key) {
        let count = self.shown.len();
        let page = st::box_max_list_height.scaled() as f32 - preview_size().y;
        let page = (page / row_height()) as usize;
        let selected = self.selected;
        self.selected = match (key, selected) {
            (Key::Enter, _) => {
                let first = (!self.query.trim().is_empty()).then_some(0);
                let row = selected.or(first).and_then(|row| self.shown.get(row));
                if let Some(&row) = row {
                    self.choose(row);
                }
                return;
            }
            _ if count == 0 => None,
            (Key::ArrowDown, None) => Some(0),
            (Key::ArrowDown, Some(row)) => Some((row + 1).min(count - 1)),
            (Key::ArrowUp, _) => selected.and_then(|row| row.checked_sub(1)),
            (Key::PageDown, None) => Some(page.saturating_sub(1).min(count - 1)),
            (Key::PageDown, Some(row)) => Some((row + page).min(count - 1)),
            (Key::PageUp, _) => selected
                .filter(|row| *row > 0)
                .map(|row| row.saturating_sub(page)),
            _ => return,
        };
        self.by_keyboard = true;
    }

    fn show_rows(&mut self, ui: &mut Ui, colors: &dyn Colors) {
        let min_height = ui.available_height().min(ui.clip_rect().height());
        if self.shown.is_empty() {
            let size = Vec2::new(ui.available_width(), min_height);
            let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
            if !self.rows.is_empty() {
                let text = tr::lng_font_not_found();
                let place = Rect::from_min_size(rect.min, rect.size() * Vec2::new(1.0, 2.0 / 3.0));
                ui.painter().text(
                    place.center(),
                    Align2::CENTER_CENTER,
                    &text,
                    tg_ui::fonts::font_id_from_style(st::normal_font),
                    colors.color("windowSubTextFg"),
                );
                response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, &text));
            }
            return;
        }
        let height = row_height();
        let skip = st::settings_info_photo_skip.scaled() as f32;
        let all = 2.0 * skip + self.shown.len() as f32 * height;
        let size = Vec2::new(ui.available_width(), all.max(min_height));
        let (list, _) = ui.allocate_exact_size(size, Sense::hover());
        let row_rect = |row: usize| {
            let top = list.top() + skip + row as f32 * height;
            Rect::from_min_size(Pos2::new(list.left(), top), Vec2::new(list.width(), height))
        };
        if std::mem::take(&mut self.scroll_to_chosen)
            && let Some(row) = self
                .shown
                .iter()
                .position(|&i| self.rows[i].id == self.chosen)
        {
            ui.scroll_to_rect(row_rect(row), Some(Align::Center));
        }
        if ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
            self.by_keyboard = false;
        }
        if self.by_keyboard
            && let Some(row) = self.selected
        {
            ui.scroll_to_rect(row_rect(row), None);
        }
        let clip = ui.clip_rect();
        let row_at = |y: f32| ((y - list.top() - skip) / height).floor().max(0.0) as usize;
        let rows = row_at(clip.top())..(row_at(clip.bottom()) + 1).min(self.shown.len());
        let mut clicked = None;
        let mut under_pointer = None;
        for place in rows {
            let index = self.shown[place];
            let row = &self.rows[index];
            let rect = row_rect(place);
            let response = ui.interact(rect, ui.scope_id().with(("font", index)), Sense::click());
            let is_chosen = row.id == self.chosen;
            response.widget_info(|| {
                WidgetInfo::selected(egui::Role::RadioButton, true, is_chosen, &row.text)
            });
            if response.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                under_pointer = Some(place);
            }
            if response.clicked() {
                clicked = Some(index);
            }
            if self.selected == Some(place) {
                let over = colors.color("windowBgOver");
                ui.painter().rect_filled(rect, CornerRadius::ZERO, over);
            }
            paint_row(ui, rect, row, is_chosen, colors);
        }
        if !self.by_keyboard {
            if self.selected != under_pointer {
                ui.ctx().request_repaint();
            }
            self.selected = under_pointer;
        }
        if let Some(index) = clicked {
            self.choose(index);
        }
    }
}

fn take_keys(ctx: &Context) -> Vec<Key> {
    let keys = [
        Key::ArrowDown,
        Key::ArrowUp,
        Key::PageDown,
        Key::PageUp,
        Key::Enter,
    ];
    let pressed = |key: &Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, *key));
    keys.into_iter().filter(pressed).collect()
}

fn row_height() -> f32 {
    let style = &st::settings_button;
    (style.height + style.padding.top + style.padding.bottom).scaled() as f32
}

fn paint_row(ui: &Ui, rect: Rect, row: &Row, is_chosen: bool, colors: &dyn Colors) {
    let radio = RadioStyle::from_tg(&st::langs_radio, colors);
    let style = &st::settings_button;
    let side = radio.diameter;
    let corner = Pos2::new(
        rect.left() + style.icon_left.scaled() as f32,
        rect.top() + ((rect.height() - side) / 2.0).floor(),
    );
    let seconds = st::langs_radio.duration as f32 / 1000.0;
    let id = ui.scope_id().with(("font_radio", &row.id));
    let toggled = ui
        .ctx()
        .animate_bool_with_time_and_easing(id, is_chosen, seconds, |t| t);
    let place = Rect::from_min_size(corner, Vec2::splat(side));
    paint_radio_view(ui.painter(), place, &radio, f64::from(toggled), 1.0);

    let left = style.padding.left.scaled() as f32;
    let width = rect.width() - left - style.padding.right.scaled() as f32;
    let size = st::box_font_size.scaled() as f32;
    let font = FontId::new(size, sample_family(&row.id, false));
    let text = one_line(
        ui.painter(),
        &row.text,
        font,
        colors.color("windowFg"),
        width,
    );
    let top = rect.center().y - text.size().y / 2.0;
    let at = Pos2::new(rect.left() + left, top);
    ui.painter().galley(at, text, colors.color("windowFg"));
}

fn one_line(
    painter: &Painter,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let mut job = LayoutJob {
        wrap: TextWrapping::truncate_at_width(width),
        ..LayoutJob::default()
    };
    job.append(text, 0.0, TextFormat::simple(font, color));
    painter.layout_job(job)
}

fn preview_size() -> Vec2 {
    let width = st::box_width.scaled() as f32;
    Vec2::new(width, (width / 2.0).floor())
}

/// `PreviewPainter`: a message with a quote over the wallpaper of the chats.
fn paint_preview(ui: &mut Ui, family: &str, colors: &dyn Colors) {
    let outer = preview_size();
    let (rect, _) = ui.allocate_exact_size(outer, Sense::hover());
    {
        // `PaintBackground` for a chat three times as high as wide, and the top of it.
        let chat = Rect::from_min_size(rect.min, Vec2::new(outer.x, outer.x * 3.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(chat));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        let background = crate::themes::active_chat_background(ui.ctx());
        if let Ok(mut background) = background.lock() {
            background.paint(&mut child, chat, None);
        };
    }
    let px = |value: tg_ui::tg_style::Pixels| value.scaled() as f32;
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let size = px(st::fsize);
    let name_font = FontId::new(size, sample_family(family, true));
    let text_font = FontId::new(size, sample_family(family, false));
    let service = colors.color("msgInServiceFg");
    let text_fg = colors.color("historyTextInFg");
    let skip = px(st::box_row_padding.left);
    let padding = st::msg_padding;
    let reply = st::history_reply_padding;
    let max_width = px(st::box_width) - 2.0 * skip - px(padding.left) - px(padding.right);

    let wide = |text: String, font: &FontId, color| {
        painter
            .layout_no_wrap(text, font.clone(), color)
            .size()
            .x
            .ceil()
    };
    let name = tr::lng_settings_chat_message_reply_from();
    let quote = tr::lng_background_text2();
    let message = tr::lng_background_text1();
    let beside = px(reply.left) + px(reply.right);
    let width = [
        beside + wide(name.clone(), &name_font, service),
        beside + wide(quote.clone(), &text_font, text_fg),
        wide(message.clone(), &text_font, text_fg),
    ]
    .into_iter()
    .fold(0.0, f32::max)
    .clamp(MIN_TEXT_WIDTH, max_width);

    let inner = width - px(reply.left);
    let name = one_line(&painter, &name, name_font, service, inner);
    let quote = one_line(&painter, &quote, text_font.clone(), text_fg, inner);
    let message = painter.layout(message, text_font, text_fg, width);
    let line = |galley: &egui::Galley| galley.size().y.round();
    let quote_top = px(st::history_reply_top);
    let quote_height = px(reply.top) + line(&name) + line(&quote) + px(reply.bottom);
    let message_top = quote_top + quote_height + px(st::history_reply_bottom);
    let content = Vec2::new(width, message_top + message.size().y.round());

    let around = Vec2::new(
        px(padding.left) + px(padding.right),
        px(padding.top) + px(padding.bottom),
    );
    let bubble_size = content + around;
    let top = ((outer.y - bubble_size.y) / 2.0).floor();
    let corner = rect.min + Vec2::new(skip, top.max(px(st::msg_margin.top)));
    let bubble = Rect::from_min_size(corner, bubble_size);
    paint_bubble(&painter, bubble, colors);

    let at = bubble.min + Vec2::new(px(padding.left), px(padding.top));
    let bar = Rect::from_min_size(
        at + Vec2::new(px(st::msg_reply_bar_pos.x), quote_top),
        Vec2::new(width, quote_height),
    );
    let block = &st::message_text_style.blockquote;
    let radius = CornerRadius::same(px(block.radius) as u8);
    let color = colors.color("msgInReplyBarColor");
    let edge = bar.left() + px(block.outline);
    let left = Rect::from_min_max(bar.min, Pos2::new(edge, bar.bottom()));
    let right = Rect::from_min_max(Pos2::new(edge, bar.top()), bar.max);
    for (part, opacity) in [(left, OUTLINE_OPACITY), (right, QUOTE_OPACITY)] {
        painter
            .with_clip_rect(part.intersect(painter.clip_rect()))
            .rect_filled(bar, radius, color.gamma_multiply(opacity));
    }
    let name_at = bar.min + Vec2::new(px(reply.left), px(reply.top));
    let quote_at = name_at + Vec2::new(0.0, line(&name));
    painter.galley(name_at, name, service);
    painter.galley(quote_at, quote, text_fg);
    painter.galley(at + Vec2::new(0.0, message_top), message, text_fg);
}

/// The bubble of a received message with its tail and shadow.
fn paint_bubble(painter: &Painter, bubble: Rect, colors: &dyn Colors) {
    let large = st::bubble_radius_large.scaled() as u8;
    let radius = CornerRadius {
        sw: 0,
        ..CornerRadius::same(large)
    };
    let tail_icon = st::history_bubble_tail_in_left;
    let tail = tail_icon.scaled_size().map_or(Vec2::ZERO, |size| {
        Vec2::new(size.width as f32, size.height as f32)
    });
    let below = Vec2::new(0.0, st::msg_shadow.scaled() as f32);
    let shadow = colors.color("msgInShadow");
    let under = Rect::from_min_max(
        Pos2::new(bubble.left() - tail.x, bubble.bottom()),
        Pos2::new(bubble.right(), bubble.bottom() + below.y),
    );
    painter
        .with_clip_rect(under.intersect(painter.clip_rect()))
        .rect_filled(
            bubble.translate(below).with_min_x(bubble.left() - tail.x),
            radius,
            shadow,
        );
    painter.rect_filled(bubble, radius, colors.color("msgInBg"));
    let place = Rect::from_min_size(bubble.left_bottom() - tail, tail);
    paint_style_icon(painter, place, tail_icon, &ColorsResolver(colors), None);
}

#[cfg(test)]
#[path = "font_box_tests.rs"]
mod tests;
