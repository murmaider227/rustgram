//! Boxes over the settings: a title, a body that scrolls, and buttons under it.
//!
//! Port origin: `Telegram/lib_ui/ui/layers/box_content.cpp` and
//! `Telegram/lib_ui/ui/layers/generic_box.cpp`.
//!
//! The page that owns a box keeps its state and draws it in every frame with [`SettingsBox::show`].
//! A box drawn after another one lies over it. Escape and a click beside a box go one step back
//! ([`tg_ui::over`]), Enter is the first button.

use egui::{
    Align2, Area, Context, CornerRadius, Id, Key, LayerId, Modifiers, Order, Pos2, Rect, Sense,
    Shape, Ui, UiBuilder, Vec2, WidgetInfo,
};
use tg_ui::fonts::font_id_from_style;
use tg_ui::over::Over;
use tg_ui::painter::BoxShadow;
use tg_ui::stand_in::{BoxStyle, Colors, RoundButtonStyle, ScrollAreaStyle};
use tg_ui::tg_style::st;
use tg_ui::widgets::input_field::cover_fields;
use tg_ui::widgets::scroll_area::TgScrollArea;

use super::work::asking_button;

/// The least that stays free between a box and the edge of the window.
const WINDOW_MARGIN: f32 = 10.0;

/// A button under a box.
#[derive(Debug, Clone)]
pub struct BoxButton {
    label: String,
    attention: bool,
    busy: bool,
    enabled: bool,
}

impl BoxButton {
    /// `defaultBoxButton`.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            attention: false,
            busy: false,
            enabled: true,
        }
    }

    /// `attentionBoxButton`: it deletes or ends something.
    pub fn attention(label: impl Into<String>) -> Self {
        Self {
            attention: true,
            ..Self::new(label)
        }
    }

    /// It waits for the server: it turns, and a click does nothing.
    #[must_use]
    pub const fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// A click does nothing while it is not enabled.
    #[must_use]
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// What somebody did with a box in this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pressed {
    /// Nothing that ends it.
    Nothing,
    /// Escape, a click beside it, or the Back button of the mouse.
    Back,
    /// The button with this number, in the order of [`SettingsBox::button`].
    Button(usize),
}

impl Pressed {
    /// Whether the box closes: one step back, or its button `cancel`.
    #[must_use]
    pub fn closes(self, cancel: usize) -> bool {
        self == Self::Back || self == Self::Button(cancel)
    }
}

/// One box. See the top of this file.
pub struct SettingsBox<'a> {
    id: &'a str,
    title: String,
    additional: String,
    width: f32,
    buttons: Vec<BoxButton>,
    left: Option<BoxButton>,
    by_enter: bool,
    content_height: Option<f32>,
}

/// What is kept of a box between two frames.
#[derive(Debug, Clone, Copy)]
struct Shown {
    since: f64,
    size: Vec2,
}

impl<'a> SettingsBox<'a> {
    /// A box `st::boxWideWidth` wide. `id` tells it from the other boxes.
    pub fn new(id: &'a str, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            additional: String::new(),
            width: st::box_wide_width.scaled() as f32,
            buttons: Vec::new(),
            left: None,
            by_enter: true,
            content_height: None,
        }
    }

    /// `st::boxWidth`: a question or a short list.
    #[must_use]
    pub fn narrow(mut self) -> Self {
        self.width = st::box_width.scaled() as f32;
        self
    }

    /// The gray text after the title: how many are chosen.
    #[must_use]
    pub fn additional(mut self, text: impl Into<String>) -> Self {
        self.additional = text.into();
        self
    }

    /// Adds a button to the left of those before it (`BoxContent::addButton`).
    #[must_use]
    pub fn button(mut self, button: BoxButton) -> Self {
        self.buttons.push(button);
        self
    }

    /// The button on the left side. It is number `usize::MAX`.
    #[must_use]
    pub fn left_button(mut self, button: BoxButton) -> Self {
        self.left = Some(button);
        self
    }

    /// Enter is for the body of the box and not for the first button.
    #[must_use]
    pub const fn enter_is_for_body(mut self) -> Self {
        self.by_enter = false;
        self
    }

    /// The height of all between the title and the buttons, whatever is in it
    /// (`setMinHeight` with `setMaxHeight`).
    #[must_use]
    pub const fn content_height(mut self, height: f32) -> Self {
        self.content_height = Some(height);
        self
    }

    /// Draws the box over the window. `pinned` stays under the title while `body` scrolls.
    pub fn show(
        self,
        ctx: &Context,
        colors: &dyn Colors,
        pinned: impl FnOnce(&mut Ui),
        body: impl FnOnce(&mut Ui),
    ) -> Pressed {
        let style = BoxStyle::default_box(colors);
        let area_id = Id::unique(("tg_settings_box", self.id));
        let over = Over::page(ctx, ("tg_settings_box", self.id));
        let now = ctx.input(|i| i.time);
        if over.is_new() {
            ctx.move_to_top(LayerId::new(Order::Foreground, area_id));
            ctx.data_mut(|d| {
                d.insert_temp(
                    area_id,
                    Shown {
                        since: now,
                        size: Vec2::ZERO,
                    },
                );
            });
        }
        let last = ctx.data(|d| d.get_temp::<Shown>(area_id));
        let last = last.unwrap_or(Shown {
            since: now,
            size: Vec2::ZERO,
        });
        let duration = f64::from(style.duration_ms.max(1)) / 1000.0;
        let progress = ((now - last.since) / duration).clamp(0.0, 1.0) as f32;
        if progress < 1.0 {
            ctx.request_repaint();
        }

        let mut pressed = Pressed::Nothing;
        let main_is_ready = self.buttons.first().is_some_and(|b| b.enabled && !b.busy);
        // Enter on a button somebody went to with Tab is a click on that button.
        let enter_is_free = ctx.memory(|m| m.focused()).is_none() || ctx.text_edit_focused();
        if self.by_enter
            && main_is_ready
            && enter_is_free
            && over.is_top()
            && !over.is_new()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
        {
            pressed = Pressed::Button(0);
        }

        let window = tg_ui::layers::window_body(ctx);
        let width = self.width.min(window.width() - 2.0 * WINDOW_MARGIN);
        let height = last.size.y.min(window.height() - 2.0 * WINDOW_MARGIN);
        let corner = Pos2::new(
            (window.center().x - width * 0.5).round(),
            (window.center().y - height * 0.5).round(),
        );
        let is_measured = last.size.y > 0.0;
        let has_buttons = !self.buttons.is_empty() || self.left.is_some();
        let footer = if has_buttons {
            style.button_padding.vertical() + style.button_height
        } else {
            0.0
        };

        cover_fields(ctx, !over.is_top());
        let beside = Area::new(area_id)
            .order(Order::Foreground)
            .fixed_pos(window.min)
            .constrain(false)
            .show(ctx, |ui| {
                ui.set_clip_rect(window);
                let (_, scrim) = ui.allocate_exact_size(window.size(), Sense::click());
                tg_ui::dim::dim(ui.painter(), window, progress);
                let card = Rect::from_min_size(corner, Vec2::new(width, height));
                // A click between the rows of the box is not a click beside it.
                ui.interact(card, area_id.with("card"), Sense::click());
                ui.multiply_opacity(if is_measured { progress } else { 0.0 });
                BoxShadow::new(style.shadow).paint_with_opacity(
                    ctx,
                    ui.painter(),
                    card,
                    style.radius,
                    style.shadow.opacity,
                );
                let back = ui.painter().add(Shape::Noop);
                let place = Rect::from_min_max(corner, Pos2::new(corner.x + width, f32::INFINITY));
                let mut inner = ui.new_child(UiBuilder::new().max_rect(place));
                let ui = &mut inner;
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.set_width(width);
                if !self.title.is_empty() {
                    paint_title(ui, &self.title, &self.additional, &style, colors);
                }
                let titled = ui.min_rect().height();
                pinned(ui);
                let used = ui.min_rect().height();
                let mut top_line = None;
                let mut room = (window.height() - 2.0 * WINDOW_MARGIN - used - footer).max(80.0);
                if let Some(height) = self.content_height {
                    room = room.min((height - (used - titled)).max(80.0));
                    let line = Rect::from_min_size(
                        Pos2::new(corner.x, corner.y + used),
                        Vec2::new(width, st::line_width.scaled() as f32),
                    );
                    top_line = Some(line);
                }
                TgScrollArea::new(self.id, ScrollAreaStyle::solid(colors))
                    .max_height(room)
                    .fit_content(self.content_height.is_none())
                    .show_shadows(true)
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.ctx().data_mut(|d| d.insert_temp(in_box_key(), true));
                        body(ui);
                        ui.ctx().data_mut(|d| d.insert_temp(in_box_key(), false));
                    });
                if let Some(line) = top_line {
                    ui.painter()
                        .rect_filled(line, CornerRadius::ZERO, colors.color("shadowFg"));
                }
                if has_buttons
                    && let Some(number) =
                        show_buttons(ui, &self.buttons, self.left.as_ref(), &style, colors)
                {
                    pressed = Pressed::Button(number);
                }
                let size = ui.min_rect().size();
                let card = Rect::from_min_size(corner, Vec2::new(width, size.y));
                ui.painter().set(
                    back,
                    Shape::rect_filled(
                        card,
                        CornerRadius::same(style.radius.round() as u8),
                        style.bg.gamma_multiply(progress),
                    ),
                );
                if (size.y - last.size.y).abs() > 0.5 {
                    let shown = Shown { size, ..last };
                    ctx.data_mut(|d| d.insert_temp(area_id, shown));
                    ctx.request_repaint();
                }
                let at = ctx.pointer_interact_pos();
                scrim.clicked() && at.is_none_or(|at| !card.contains(at))
            })
            .inner;
        cover_fields(ctx, false);

        // The first frame of a box is not a step out of it.
        if !over.is_new() && pressed == Pressed::Nothing && (over.back() || over.beside(beside)) {
            pressed = Pressed::Back;
        }
        pressed
    }
}

fn paint_title(ui: &mut Ui, title: &str, additional: &str, style: &BoxStyle, colors: &dyn Colors) {
    let width = ui.available_width();
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, style.title_height), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Heading, true, title));
    let left = st::box_title_position.x.scaled() as f32;
    let font = font_id_from_style(st::box_title_font);
    let gray = font_id_from_style(st::normal_font);
    let more = (!additional.is_empty()).then(|| {
        let color = colors.color("boxTitleAdditionalFg");
        ui.painter()
            .layout_no_wrap(additional.to_owned(), gray, color)
    });
    let skip = more.as_ref().map_or(0.0, |more| more.size().x + 9.0);
    let mut job = egui::text::LayoutJob::simple_singleline(
        title.to_owned(),
        font,
        colors.color("boxTitleFg"),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width - 2.0 * left - skip);
    let galley = ui.painter().layout_job(job);
    let at = Pos2::new(rect.left() + left, rect.center().y - galley.size().y * 0.5);
    let end = at.x + galley.size().x;
    ui.painter().galley(at, galley, colors.color("boxTitleFg"));
    if let Some(more) = more {
        let y = rect.center().y - more.size().y * 0.5;
        let color = colors.color("boxTitleAdditionalFg");
        ui.painter().galley(Pos2::new(end + 9.0, y), more, color);
    }
}

/// The row of buttons; the number of the one that was clicked.
fn show_buttons(
    ui: &mut Ui,
    buttons: &[BoxButton],
    left: Option<&BoxButton>,
    style: &BoxStyle,
    colors: &dyn Colors,
) -> Option<usize> {
    let mut clicked = None;
    let mut show = |ui: &mut Ui, number: usize, button: &BoxButton| {
        let look = if button.attention {
            RoundButtonStyle::attention_box(colors)
        } else {
            RoundButtonStyle::default_box(colors)
        };
        if asking_button(ui, &button.label, look, button.busy, button.enabled, colors) {
            clicked = Some(number);
        }
    };
    ui.add_space(style.button_padding.top);
    let size = Vec2::new(ui.available_width(), style.button_height);
    let (row, _) = ui.allocate_exact_size(size, Sense::hover());
    let row = row.shrink2(Vec2::new(style.button_padding.right, 0.0));
    let right = egui::Layout::right_to_left(egui::Align::Center);
    ui.scope_builder(UiBuilder::new().max_rect(row).layout(right), |ui| {
        ui.spacing_mut().item_spacing.x = style.button_padding.left;
        for (number, button) in buttons.iter().enumerate() {
            show(ui, number, button);
        }
        if let Some(button) = left {
            let left = egui::Layout::left_to_right(egui::Align::Center);
            ui.with_layout(left, |ui| show(ui, usize::MAX, button));
        }
    });
    ui.add_space(style.button_padding.bottom);
    clicked
}

/// A paragraph of a box (`boxLabel` in `boxRowPadding`).
pub fn box_text(ui: &mut Ui, text: &str, colors: &dyn Colors) {
    paragraph(ui, text, colors.color("boxTextFg"));
}

/// Why a box was not saved; nothing without an `error`.
pub fn box_error(ui: &mut Ui, error: Option<&str>, colors: &dyn Colors) {
    if let Some(text) = error {
        ui.add_space(6.0);
        paragraph(ui, text, colors.color("boxTextFgError"));
        ui.add_space(6.0);
    }
}

fn paragraph(ui: &mut Ui, text: &str, color: egui::Color32) {
    let pad = st::box_row_padding;
    let (left, right) = (pad.left.scaled() as f32, pad.right.scaled() as f32);
    let width = ui.available_width() - left - right;
    let font = font_id_from_style(st::normal_font);
    let galley = ui.painter().layout(text.to_owned(), font, color, width);
    let size = Vec2::new(ui.available_width(), galley.size().y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, text));
    let at = Align2::LEFT_TOP.pos_in_rect(&rect) + Vec2::new(left, 0.0);
    ui.painter().galley(at, galley, color);
}

/// Something of a box with the padding of its rows (`BoxContent::addRow`): a field.
pub fn box_row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let pad = st::box_row_padding;
    let (left, right) = (pad.left.scaled() as f32, pad.right.scaled() as f32);
    ui.horizontal(|ui| {
        ui.add_space(left);
        let width = ui.available_width() - right;
        ui.vertical(|ui| {
            ui.set_width(width);
            add(ui)
        })
        .inner
    })
    .inner
}

/// `Ui::MakeConfirmBox`: a question with "Cancel" and a button that does it.
pub fn confirm_box(
    ctx: &Context,
    id: &str,
    title: &str,
    text: &str,
    button: BoxButton,
    more: impl FnOnce(&mut Ui),
    colors: &dyn Colors,
) -> Pressed {
    SettingsBox::new(id, title)
        .narrow()
        .button(button)
        .button(BoxButton::new(tg_lang::tr::lng_cancel()))
        .show(
            ctx,
            colors,
            |_| {},
            |ui| {
                if title.is_empty() {
                    ui.add_space(st::box_padding.top.scaled() as f32);
                }
                box_text(ui, text, colors);
                more(ui);
                ui.add_space(st::box_padding.bottom.scaled() as f32);
            },
        )
}

fn in_box_key() -> Id {
    Id::unique("tg_settings_in_box")
}

/// Whether what is drawn now is the body of a box: a card needs no frame there.
#[must_use]
pub fn is_in_box(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(in_box_key())).unwrap_or(false)
}

/// A box in which every change counts at once, with "Close"; `true`: it was closed.
#[must_use]
pub fn panel_box(
    ctx: &Context,
    id: &str,
    title: &str,
    colors: &dyn Colors,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let pressed = SettingsBox::new(id, title)
        .button(BoxButton::new(tg_lang::tr::lng_close()))
        .enter_is_for_body()
        .show(
            ctx,
            colors,
            |_| {},
            |ui| {
                if title.is_empty() {
                    ui.add_space(10.0);
                }
                body(ui);
                ui.add_space(8.0);
            },
        );
    pressed.closes(0)
}
