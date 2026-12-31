//! The quick reaction at the corner of a bubble: with the pointer on it, it unfolds into the other
//! reactions of the chat.
//!
//! Port of `HistoryView::Reactions::Button` and `Manager`
//! (`history/view/reactions/history_view_reactions_button.cpp`) and of
//! `HistoryView::Reactions::Strip` (`history_view_reactions_strip.cpp`).

use egui::{Color32, CursorIcon, Pos2, Rect, Sense, Ui, Vec2};
use tg_app_core::stand_in::types::MsgId;
use tg_app_info::dialogs::entry_menu::{EntryMenu, EntryMenuRow};
use tg_ui::anim::{SimpleAnimation, Transition};
use tg_ui::painter::BoxShadow;
use tg_ui::stand_in::{BoxShadowStyle, Point, PopupMenuStyle};
use tg_ui::tg_style::st;

use crate::history::look;
use crate::history::theme::HistoryColors;

/// `kActivateDuration`, `kExpandDuration`, `kCollapseDuration`, `kHoverScaleDuration`.
const ACTIVATE_MS: u32 = 150;
const EXPAND_MS: u32 = 300;
const COLLAPSE_MS: u32 = 250;
const HOVER_MS: u32 = 200;
/// `kButtonExpandDelay`, in seconds: the pointer rests that long on the button.
const EXPAND_DELAY: f64 = 0.025;
/// `Button::ScaleForState(State::Shown)`: smaller until the pointer is near.
const SHOWN_SCALE: f64 = 2.0 / 3.0;
/// `kHoverScale` of the reaction under the pointer.
const HOVER_SCALE: f64 = 1.24;
/// How much of its image an emoji fills: the pictures of reactions have room around them.
const EMOJI_PART: f32 = 0.75;
/// `kMaxReactionsScrollAtOnce`.
const SCROLL_AT_ONCE: f32 = 2.0;
const SET_QUICK: &str = "corner_strip:set_quick";

fn px(value: tg_ui::tg_style::Pixels) -> f32 {
    value.raw() as f32
}

/// From one reaction to the next.
fn step() -> f32 {
    px(st::reaction_corner_size.height) + px(st::reaction_corner_skip)
}

/// What was done with the strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StripAction {
    /// A reaction was clicked.
    React(String),
    /// «Set as Quick» in the menu of one.
    SetQuick(String),
}

/// Where the button stands and what it looks like in this frame.
pub(super) struct StripPlace {
    /// The button at its full size.
    pub button: Rect,
    /// The part of the list on screen.
    pub visible: Rect,
    pub opacity: f32,
    pub now: f64,
    pub reduced_motion: bool,
}

/// The button of the message under the pointer.
#[derive(Debug, Default)]
pub(super) struct CornerStrip {
    of: MsgId,
    reactions: Vec<String>,
    is_inside: bool,
    is_active: bool,
    /// Where the pointer rests on the closed button, and since when.
    rests: Option<(Pos2, f64)>,
    /// How much higher than the button the strip is.
    added: SimpleAnimation,
    size: SimpleAnimation,
    goes_up: bool,
    scroll: f32,
    /// A strip that was scrolled far fades instead of scrolling back (`CollapseType::Fade`).
    fades: bool,
    /// The reaction under the pointer, and the one before it.
    hovered: Option<usize>,
    left: Option<usize>,
    hover: SimpleAnimation,
    menu: EntryMenu,
    menu_of: String,
}

impl CornerStrip {
    /// The strip belongs to `msg_id` now; `reactions` is asked for a new one. The `quick` one is
    /// the first (`Data::LookupPossibleReactions`), when the chat allows it.
    pub(super) fn follow(
        &mut self,
        msg_id: MsgId,
        quick: &str,
        reactions: impl FnOnce() -> Vec<String>,
    ) {
        if self.of == msg_id {
            return;
        }
        let mut reactions = reactions();
        // The same emoji comes with and without the sign that it is a picture.
        let plain = |key: &str| key.trim().replace('\u{fe0f}', "");
        let is_quick = |key: &String| plain(key) == plain(quick);
        if let Some(at) = reactions.iter().position(is_quick) {
            reactions[..=at].rotate_right(1);
        }
        *self = Self {
            of: msg_id,
            reactions,
            ..Self::default()
        };
    }

    /// Whether the menu of a reaction is open: the strip stays then.
    pub(super) const fn has_menu(&self) -> bool {
        self.menu.is_open()
    }

    pub(super) const fn message(&self) -> MsgId {
        self.of
    }

    /// `_expandedInnerHeight - _collapsed.height()`: all reactions but the first.
    fn full_added(&self) -> f32 {
        match self.reactions.len() {
            0 | 1 => 0.0,
            count => (count - 1) as f32 * step() + 2.0 * px(st::reaction_expanded_skip),
        }
    }

    fn open_added(&self) -> f32 {
        self.full_added()
            .min(px(st::reaction_corner_added_height_max))
    }

    fn scroll_max(&self) -> f32 {
        self.full_added() - self.open_added()
    }

    /// `Button::applyParameters`: what the pointer at `pointer` does to the button.
    fn follow_pointer(&mut self, pointer: Option<Pos2>, place: &StripPlace) -> Rect {
        let now = place.now;
        let was_added = self.added.sample(now, self.target_added()) as f32;
        if !self.is_inside && !self.added.animating() {
            let room = self.open_added();
            let shadow = st::reaction_corner_shadow;
            let (top, bottom) = (
                place.button.top() - px(shadow.top),
                place.button.bottom() + px(shadow.bottom),
            );
            self.goes_up =
                top - room >= place.visible.top() || bottom + room > place.visible.bottom();
            if was_added <= 0.0 {
                self.scroll = 0.0;
            }
        }
        let rect = self.strip_rect(place.button, was_added);
        let holds = |rect: Rect| pointer.is_some_and(|at| rect.contains(at));
        let near = rect.expand(px(st::reaction_corner_active_area_padding.left));
        let is_active = holds(near) || self.has_menu();
        let is_wanted = holds(rect) || (is_active && self.is_inside);
        let is_inside = match (is_wanted, self.is_inside, pointer) {
            (true, false, Some(at)) => {
                let since = self.rests.filter(|(rest, _)| *rest == at);
                let since = since.map_or(now, |(_, since)| since);
                self.rests = Some((at, since));
                now - since >= EXPAND_DELAY
            }
            _ => {
                self.rests = None;
                is_wanted
            }
        };
        let ms = |ms: u32| if place.reduced_motion { 0 } else { ms };
        if is_inside != self.is_inside {
            if !self.added.animating() {
                self.fades = self.scroll >= px(st::reaction_collapse_fade_threshold);
            }
            self.is_inside = is_inside;
            let length = ms(if is_inside { EXPAND_MS } else { COLLAPSE_MS });
            let target = self.target_added();
            let from = f64::from(was_added);
            self.added
                .start(now, from, target, length, Transition::EaseOutCirc);
        }
        if is_active != self.is_active {
            let from = self.size.sample(now, self.target_size());
            self.is_active = is_active;
            let target = self.target_size();
            self.size
                .start(now, from, target, ms(ACTIVATE_MS), Transition::SineInOut);
        }
        rect
    }

    fn target_added(&self) -> f64 {
        if self.is_inside {
            f64::from(self.open_added())
        } else {
            0.0
        }
    }

    const fn target_size(&self) -> f64 {
        if self.is_active { 1.0 } else { SHOWN_SCALE }
    }

    fn strip_rect(&self, button: Rect, added: f32) -> Rect {
        if self.goes_up {
            Rect::from_min_max(button.min - Vec2::new(0.0, added), button.max)
        } else {
            Rect::from_min_max(button.min, button.max + Vec2::new(0.0, added))
        }
    }

    /// `Manager::computeButtonLink`: which reaction is at `at`.
    fn index_at(&self, rect: Rect, at: Pos2) -> Option<usize> {
        let last = self.reactions.len().checked_sub(1)?;
        let from_first = if self.goes_up {
            rect.bottom() - at.y
        } else {
            at.y - rect.top()
        };
        let place = from_first + self.scroll + px(st::reaction_corner_skip) / 2.0;
        Some(((place / step()).max(0.0) as usize).min(last))
    }

    /// `Button::consumeWheelEvent`: the wheel goes through the reactions and not through the chat.
    fn take_wheel(&mut self, ui: &Ui) {
        let end = self.scroll_max();
        if !self.is_inside || end <= 0.0 {
            return;
        }
        let wheel = ui.input_mut(|input| std::mem::take(&mut input.smooth_scroll_delta));
        let most = step() * SCROLL_AT_ONCE;
        let shift = if self.goes_up { wheel.y } else { -wheel.y };
        self.scroll = (self.scroll + shift.clamp(-most, most)).clamp(0.0, end);
    }

    /// Shows the button or the strip over the messages; `painted` gets where it keeps the pointer.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        place: &StripPlace,
        emoji: &mut tg_emoji::egui_ext::EmojiTextureCache,
        colors: &HistoryColors,
        painted: &mut Vec<Rect>,
    ) -> Option<StripAction> {
        if self.reactions.is_empty() {
            return None;
        }
        let pointer = ui
            .rect_contains_pointer(place.visible)
            .then(|| ui.input(|input| input.pointer.latest_pos()))
            .flatten();
        let rect = self.follow_pointer(pointer, place);
        let added = self.added.sample(place.now, self.target_added()) as f32;
        let size = self.size.sample(place.now, self.target_size()) as f32;
        let area = if added > 0.0 || self.is_inside {
            rect
        } else {
            Rect::from_center_size(rect.center(), rect.size() * size)
        };
        painted.push(if self.is_inside {
            area.expand(px(st::reaction_corner_active_area_padding.left))
        } else {
            area
        });
        let id = ui.scope_id().with(("tg_corner_strip", self.of.0));
        let resp = ui.interact(area, id, Sense::click());
        resp.widget_info(|| {
            let name = format!("Quick React (message {})", self.of.0);
            egui::WidgetInfo::labeled(egui::Role::Button, true, name)
        });
        let hovered = pointer
            .filter(|_| resp.hovered())
            .and_then(|at| self.index_at(rect, at));
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            self.take_wheel(ui);
        }
        if hovered != self.hovered {
            self.left = std::mem::replace(&mut self.hovered, hovered);
            let length = if place.reduced_motion { 0 } else { HOVER_MS };
            self.hover
                .start(place.now, 0.0, 1.0, length, Transition::SineInOut);
        }
        self.paint(ui, (area, rect, added), place, size, emoji, colors);
        if self.added.animating()
            || self.size.animating()
            || self.hover.animating()
            || self.rests.is_some()
        {
            ui.ctx().request_repaint();
        }

        let at_pointer = hovered.and_then(|index| self.reactions.get(index).cloned());
        if resp.secondary_clicked()
            && let Some(key) = &at_pointer
            && self.reactions.first() != Some(key)
            && let Some(at) = pointer
        {
            self.menu_of.clone_from(key);
            self.menu.open_at(ui.ctx(), at);
        }
        if let Some(key) = self.show_menu(ui, colors) {
            return Some(StripAction::SetQuick(key));
        }
        (resp.clicked() && !self.has_menu())
            .then_some(at_pointer)
            .flatten()
            .map(StripAction::React)
    }

    /// `Manager::showContextMenu`; the reaction that is the quick one from now on.
    fn show_menu(&mut self, ui: &Ui, colors: &HistoryColors) -> Option<String> {
        if !self.menu.is_open() {
            return None;
        }
        let ui_colors = colors.ui_colors();
        let picked = self.menu.show(
            ui.ctx(),
            egui::Id::unique("tg_corner_strip_menu"),
            &[EntryMenuRow::action(
                SET_QUICK,
                tg_lang::tr::lng_context_set_as_quick(),
                Some(st::menu_icon_fave),
            )],
            &PopupMenuStyle::from_tg(&st::popup_menu_with_icons, &ui_colors),
            &tg_ui::theme::ColorsResolver(&ui_colors),
        );
        picked.map(|_| self.menu_of.clone())
    }

    /// `Manager::paintInnerGradients`: reactions that go on beyond the strip fade at its ends.
    fn paint_edges(
        &self,
        painter: &egui::Painter,
        area: Rect,
        (scroll, ratio): (f32, f32),
        back: Color32,
        radius: f32,
    ) {
        let (start, size) = (
            px(st::reaction_gradient_start),
            px(st::reaction_gradient_size),
        );
        let before = scroll;
        let after = self.scroll_max() - scroll;
        let (top, bottom) = if self.goes_up {
            (after, before)
        } else {
            (before, after)
        };
        let side = area.shrink2(Vec2::new(0.0, start));
        for (scrolled, full, clear) in [
            (top, side.top(), side.top() + size),
            (bottom, side.bottom(), side.bottom() - size),
        ] {
            if scrolled <= 0.0 {
                continue;
            }
            let shown = (ratio * scrolled / px(st::reaction_gradient_fade_size)).min(1.0);
            let solid = back.gamma_multiply(shown);
            let mut mesh = egui::Mesh::default();
            for (y, color) in [(full, solid), (clear, Color32::TRANSPARENT)] {
                mesh.colored_vertex(Pos2::new(area.left(), y), color);
                mesh.colored_vertex(Pos2::new(area.right(), y), color);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(1, 2, 3);
            painter.add(mesh);
            // Between the end and the gradient the strip is empty; its corners stay round.
            let end = Rect::from_x_y_ranges(
                area.x_range(),
                egui::Rangef::new(
                    full,
                    if full < clear {
                        area.top()
                    } else {
                        area.bottom()
                    },
                )
                .as_positive(),
            );
            let round = egui::CornerRadius::same(radius.round() as u8);
            painter
                .with_clip_rect(painter.clip_rect().intersect(end))
                .rect_filled(area, round, solid);
        }
    }

    /// `Manager::paintButton`.
    fn paint(
        &self,
        ui: &Ui,
        (area, rect, added): (Rect, Rect, f32),
        place: &StripPlace,
        size: f32,
        emoji: &mut tg_emoji::egui_ext::EmojiTextureCache,
        colors: &HistoryColors,
    ) {
        let mut painter = ui.painter().clone();
        painter.multiply_opacity(place.opacity);
        let image = px(st::reaction_corner_image) * EMOJI_PART;
        let ratio = match self.open_added() {
            open if open > 0.0 => (added / open).clamp(0.0, 1.0),
            _ => 0.0,
        };
        let (from, to) = (area.height().min(rect.width()) / 2.0, rect.width() / 2.0);
        let radius = if added > 0.0 {
            let closed = px(st::reaction_corner_size.height) / 2.0;
            closed + (to - closed) * ratio
        } else {
            from
        };
        let back = look::named(colors, "windowBg");
        BoxShadow::new(BoxShadowStyle {
            blur_radius: px(st::reaction_corner_shadow.left),
            offset: Point::new(0.0, 0.0),
            opacity: f32::from(look::named(colors, "shadowFg").a()) / 255.0,
        })
        .paint(painter.ctx(), &painter, area, radius);
        let corner = egui::CornerRadius::same(radius.round() as u8);
        painter.rect_filled(area, corner, back);

        if added <= 0.0 {
            if let Some(key) = self.reactions.first() {
                let grown = if self.hovered == Some(0) {
                    HOVER_SCALE as f32
                } else {
                    1.0
                };
                let side = image * size * if self.is_inside { grown } else { 1.0 };
                let at = Rect::from_center_size(area.center(), Vec2::splat(side));
                paint_reaction(&painter, emoji, key, at, colors);
            }
            return;
        }
        let height = px(st::reaction_corner_size.height);
        let skip = (ratio * px(st::reaction_expanded_skip)).round();
        let scroll = if self.is_inside || self.fades {
            self.scroll
        } else {
            (ratio * self.scroll).round()
        };
        let (first, dir) = if self.goes_up {
            (area.bottom() - skip - height / 2.0 + scroll, -1.0)
        } else {
            (area.top() + skip + height / 2.0 - scroll, 1.0)
        };
        let clip = painter.clip_rect().intersect(area);
        let mut inside = painter.with_clip_rect(clip);
        let fading = self.fades && !self.is_inside;
        if fading {
            inside.multiply_opacity(ratio);
        }
        let hover = self.hover.value_at(place.now, 1.0);
        for (index, key) in self.reactions.iter().enumerate() {
            let center = Pos2::new(area.center().x, first + dir * index as f32 * step());
            if center.y + height < area.top() || center.y - height > area.bottom() {
                continue;
            }
            let grown = if self.hovered == Some(index) {
                hover
            } else if self.left == Some(index) {
                1.0 - hover
            } else {
                0.0
            };
            let side = image * (1.0 + (HOVER_SCALE - 1.0) * grown) as f32;
            let at = Rect::from_center_size(center, Vec2::splat(side));
            paint_reaction(&inside, emoji, key, at, colors);
        }
        self.paint_edges(
            &painter.with_clip_rect(clip),
            area,
            (scroll, ratio),
            back,
            radius,
        );
        if fading && let Some(key) = self.reactions.first() {
            // The first one comes back in its place (`reactionMainAppearShift`).
            let mut first = painter.with_clip_rect(clip);
            first.multiply_opacity(1.0 - ratio);
            let shift = px(st::reaction_main_appear_shift) * ratio;
            let y = if self.goes_up {
                area.bottom() - height / 2.0 - shift
            } else {
                area.top() + height / 2.0 + shift
            };
            let at = Rect::from_center_size(Pos2::new(area.center().x, y), Vec2::splat(image));
            paint_reaction(&first, emoji, key, at, colors);
        }
        let end = self.scroll_max() - scroll;
        let (over, under) = if self.goes_up {
            (end, scroll)
        } else {
            (scroll, end)
        };
        paint_gradient(&inside, area, back, (over, ratio), true);
        paint_gradient(&inside, area, back, (under, ratio), false);
    }
}

fn paint_reaction(
    painter: &egui::Painter,
    emoji: &mut tg_emoji::egui_ext::EmojiTextureCache,
    key: &str,
    at: Rect,
    colors: &HistoryColors,
) {
    crate::history::reaction_buttons::paint_reaction_choice(
        painter,
        emoji,
        key,
        at,
        colors.text_fg,
    );
}

/// `Manager::paintInnerGradients`: reactions that are scrolled out fade at the end they left by.
fn paint_gradient(
    painter: &egui::Painter,
    area: Rect,
    back: Color32,
    (scrolled, ratio): (f32, f32),
    is_top: bool,
) {
    if scrolled <= 0.0 {
        return;
    }
    let strength = (ratio * scrolled / px(st::reaction_gradient_fade_size)).min(1.0);
    let height = px(st::reaction_gradient_size).min(area.height() / 2.0);
    let radius = area.width() / 2.0;
    let mut mesh = egui::Mesh::default();
    let rows = height.ceil() as u32;
    for row in 0..=rows {
        let from_end = height * row as f32 / rows as f32;
        let y = if is_top {
            area.top() + from_end
        } else {
            area.bottom() - from_end
        };
        // The ends of the strip are round: nothing is painted beside them.
        let cut = (radius - from_end).max(0.0);
        let half = (radius * radius - cut * cut).max(0.0).sqrt();
        let color = back.gamma_multiply(strength * (1.0 - from_end / height));
        mesh.colored_vertex(Pos2::new(area.center().x - half, y), color);
        mesh.colored_vertex(Pos2::new(area.center().x + half, y), color);
        if row > 0 {
            let last = row * 2;
            mesh.add_triangle(last - 2, last - 1, last);
            mesh.add_triangle(last - 1, last, last + 1);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}
