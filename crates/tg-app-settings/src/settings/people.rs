//! Lists of people and groups in the settings: rows with photos, the search over them, and the box
//! that chooses some.
//!
//! Port origin: `Telegram/SourceFiles/boxes/peer_list_box.cpp`,
//! `Telegram/SourceFiles/boxes/peer_list_controllers.cpp` (`ChatsListBoxController`) and
//! `PrivacyExceptionsBoxController` in `Telegram/SourceFiles/boxes/edit_privacy_box.cpp`.

use egui::{
    Color32, Context, CornerRadius, CursorIcon, Key, Modifiers, Pos2, Rect, Role, Sense, Ui, Vec2,
    WidgetInfo,
};
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::icons::paint_style_icon;
use tg_ui::stand_in::{Colors, InputFieldStyle};
use tg_ui::tg_style::{Icon, st};
use tg_ui::theme::ColorsResolver;
use tg_ui::userpic::{EmptyUserpic, paint_vertical_gradient_circle};
use tg_ui::widgets::input_field::InputField;
use tg_ui::widgets::scroll_area::TgScrollArea;

use super::backend::PeerRef;
use super::boxes::{BoxButton, Pressed, SettingsBox};
use super::widgets::subsection_title;

/// Rows of chosen people above the search; more scroll.
const CHIPS_HEIGHT: f32 = 100.0;
const CHIP_HEIGHT: f32 = 26.0;

/// What is at the right side of a row or on its photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowMark<'a> {
    /// A row that is only clicked.
    None,
    /// Chosen or not.
    Check(bool),
    /// A link of its own (`PeerListRowWithLink`); `false`: it does nothing now.
    Link(&'a str, bool),
    /// The row does nothing (`PeerListRow::State::DisabledChecked`).
    Off,
}

/// Where a row was clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowClick {
    /// The row itself.
    Row,
    /// Its link.
    Link,
}

/// The height of a row.
#[must_use]
pub fn row_height() -> f32 {
    st::peer_list_box_item.height.scaled() as f32
}

/// People and groups whose name or username has every word of `query`.
#[must_use]
pub fn matches(peer: &PeerRef, query: &str) -> bool {
    let query = query.trim().trim_start_matches('@').to_lowercase();
    let name = peer.name.to_lowercase();
    let username = peer.username.to_lowercase();
    query
        .split_whitespace()
        .all(|word| name.contains(word) || username.contains(word))
}

fn paint_photo(ui: &Ui, rect: Rect, peer: &PeerRef, colors: &dyn Colors) {
    let bare = tg_app_core::stand_in::types::PeerId(peer.id).bare();
    EmptyUserpic::for_peer(bare, &peer.name, colors).paint_circle_or_photo(
        ui.painter(),
        rect,
        peer.id,
    );
}

fn elided(
    ui: &Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(20.0));
    ui.painter().layout_job(job)
}

/// The row of one person or group. `status` replaces the usual gray line.
pub fn person_row(
    ui: &mut Ui,
    peer: &PeerRef,
    status: Option<&str>,
    mark: RowMark<'_>,
    is_selected: bool,
    colors: &dyn Colors,
) -> Option<RowClick> {
    let photo = |ui: &Ui, rect: Rect| paint_photo(ui, rect, peer, colors);
    let status = status.unwrap_or(&peer.subtitle);
    list_row(ui, &peer.name, status, photo, mark, is_selected, colors)
}

fn list_row(
    ui: &mut Ui,
    name: &str,
    status: &str,
    photo: impl FnOnce(&Ui, Rect),
    mark: RowMark<'_>,
    is_selected: bool,
    colors: &dyn Colors,
) -> Option<RowClick> {
    let item = &st::peer_list_box_item;
    let sense = if mark == RowMark::Off {
        Sense::hover()
    } else {
        Sense::click()
    };
    let size = Vec2::new(ui.available_width(), row_height());
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| match mark {
        RowMark::Check(on) => WidgetInfo::selected(Role::CheckBox, true, on, name),
        _ => WidgetInfo::labeled(Role::Button, mark != RowMark::Off, name),
    });
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let link = match mark {
        RowMark::Link(text, enabled) => {
            let color = if enabled {
                colors.color("windowActiveTextFg")
            } else {
                colors.color("windowSubTextFg")
            };
            let font = font_id_from_style(st::normal_font);
            let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
            let right = rect.right() - item.photo_position.x.scaled() as f32;
            let at = Pos2::new(
                right - galley.size().x,
                rect.center().y - galley.size().y * 0.5,
            );
            let place = Rect::from_min_size(at, galley.size());
            let sense = if enabled {
                Sense::click()
            } else {
                Sense::hover()
            };
            let click = ui.interact(place.expand(6.0), response.id.with("link"), sense);
            click.widget_info(|| WidgetInfo::labeled(Role::Link, enabled, text));
            Some((click, place, galley, color))
        }
        _ => None,
    };
    let over_link = link.as_ref().is_some_and(|(click, ..)| click.hovered());
    if response.hovered() || over_link {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if is_selected || response.has_focus() || (response.hovered() && mark != RowMark::Off) {
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, colors.color("windowBgOver"));
    }

    let photo_size = item.photo_size.scaled() as f32;
    let left = rect.left() + item.photo_position.x.scaled() as f32;
    let place = Rect::from_min_size(
        Pos2::new(left, rect.center().y - photo_size * 0.5),
        Vec2::splat(photo_size),
    );
    photo(ui, place);
    if matches!(mark, RowMark::Check(true) | RowMark::Off) {
        let center = place.max - Vec2::splat(5.0);
        let (ring, fill) = (colors.color("windowBg"), colors.color("windowBgActive"));
        ui.painter().circle_filled(center, 9.5, ring);
        ui.painter().circle_filled(center, 8.0, fill);
        let white = Some(colors.color("windowFgActive"));
        let check = Rect::from_center_size(center, Vec2::splat(12.0));
        let resolver = ColorsResolver(colors);
        paint_style_icon(
            ui.painter(),
            check,
            st::default_checkbox_icon,
            &resolver,
            white,
        );
    }

    let text_x = rect.left() + item.name_position.x.scaled() as f32;
    let end = link
        .as_ref()
        .map_or(rect.right() - 12.0, |(_, at, ..)| at.left() - 10.0);
    let name_color = colors.color("contactsNameFg");
    let font = font_id_from_style(item.name_style.font);
    let galley = elided(ui, name, font, name_color, end - text_x);
    let name_y = rect.top() + item.name_position.y.scaled() as f32;
    ui.painter()
        .galley(Pos2::new(text_x, name_y), galley, name_color);
    let gray = colors.color("contactsStatusFg");
    let font = font_id_from_style(st::contacts_status_font);
    let galley = elided(ui, status, font, gray, end - text_x);
    let status_y = rect.top() + item.status_position.y.scaled() as f32;
    ui.painter()
        .galley(Pos2::new(text_x, status_y), galley, gray);

    let mut clicked = response.clicked().then_some(RowClick::Row);
    if let Some((click, at, galley, color)) = link {
        ui.painter().galley(at.min, galley, color);
        if click.clicked() {
            clicked = Some(RowClick::Link);
        }
    }
    clicked
}

/// Draws the rows of a long list that are on screen, and leaves room for the others. `id` tells who
/// is in a row: a click or the keyboard stays with them when the list changes.
pub fn visible_rows(
    ui: &mut Ui,
    count: usize,
    id: impl Fn(usize) -> i64,
    mut row: impl FnMut(&mut Ui, usize),
) {
    let height = row_height();
    let top = ui.cursor().top();
    let clip = ui.clip_rect();
    let first = (((clip.top() - top) / height).floor().max(0.0) as usize).min(count);
    let last = (((clip.bottom() - top) / height).ceil().max(0.0) as usize + 1).min(count);
    ui.add_space(first as f32 * height);
    for number in first..last.max(first) {
        ui.push_id(id(number), |ui| row(ui, number));
    }
    ui.add_space((count - last.max(first)) as f32 * height);
}

/// The gray line of a list without a row.
pub fn empty_line(ui: &mut Ui, text: &str, colors: &dyn Colors) {
    let size = Vec2::new(ui.available_width(), 100.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    let font = font_id_from_style(st::normal_font);
    let color = colors.color("windowSubTextFg");
    let width = rect.width() - 48.0;
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
    job.halign = egui::Align::Center;
    let galley = ui.painter().layout_job(job);
    let top = rect.center().y - galley.size().y * 0.5;
    ui.painter()
        .galley(Pos2::new(rect.center().x, top), galley, color);
}

/// The field of the search over a list.
pub fn search_field(ui: &mut Ui, id: &str, query: &mut String, colors: &dyn Colors) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        let width = ui.available_width() - 16.0;
        let hint = tr::lng_participant_filter();
        InputField::single_line(id, query, &hint, InputFieldStyle::rounded_search(colors))
            .width(width)
            .main_field()
            .show(ui);
    });
    ui.add_space(8.0);
}

/// A kind of people that is chosen as one (`SpecialRowType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecialRow {
    /// Everybody with Telegram Premium.
    Premiums,
    /// Mini Apps somebody uses.
    MiniApps,
}

impl SpecialRow {
    fn name(self) -> String {
        match self {
            Self::Premiums => tr::lng_edit_privacy_premium(),
            Self::MiniApps => tr::lng_edit_privacy_miniapps(),
        }
    }

    fn status(self) -> String {
        match self {
            Self::Premiums => tr::lng_edit_privacy_premium_status(),
            Self::MiniApps => tr::lng_edit_privacy_miniapps_status(),
        }
    }

    fn paint(self, ui: &Ui, rect: Rect, colors: &dyn Colors) {
        let (top, bottom, icon): (_, _, Icon) = match self {
            Self::Premiums => (
                "premiumButtonBg1",
                "premiumButtonBg3",
                st::settings_privacy_premium,
            ),
            Self::MiniApps => (
                "historyPeer6UserpicBg",
                "historyPeer6UserpicBg2",
                st::window_filter_type_bots,
            ),
        };
        paint_vertical_gradient_circle(ui.painter(), rect, colors.color(top), colors.color(bottom));
        let inner = Rect::from_center_size(rect.center(), rect.size() * 0.55);
        let white = Some(Color32::WHITE);
        paint_style_icon(ui.painter(), inner, icon, &ColorsResolver(colors), white);
    }
}

/// The state of a box that chooses people and groups.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PeoplePicker {
    /// What is searched.
    pub query: String,
    /// Who is chosen, in the order of the clicks.
    pub chosen: Vec<i64>,
    /// The kind of people that can be chosen, and whether it is.
    pub special: Option<(SpecialRow, bool)>,
    /// Whose row the arrow keys are at.
    at: Option<i64>,
    /// That row is not on screen yet.
    scrolls: bool,
}

/// What a frame of the picker ends with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picked {
    /// It stays open.
    Nothing,
    /// "Cancel", Escape or a click beside it.
    Cancelled,
    /// "Save".
    Saved,
}

/// How a picker looks.
pub struct PickerLook<'a> {
    /// Tells it from other boxes.
    pub id: &'a str,
    pub title: String,
    /// The text of the first button.
    pub done: String,
    /// The answer of the server is waited for.
    pub busy: bool,
    pub error: Option<&'a str>,
}

impl PeoplePicker {
    /// A picker with `chosen` people.
    #[must_use]
    pub fn new(chosen: Vec<i64>, special: Option<(SpecialRow, bool)>) -> Self {
        Self {
            chosen,
            special,
            ..Self::default()
        }
    }

    fn toggle(&mut self, id: i64) {
        if let Some(at) = self.chosen.iter().position(|there| *there == id) {
            self.chosen.remove(at);
        } else {
            self.chosen.push(id);
        }
        // `MultiSelect::addItem`: the next name is typed anew.
        self.query.clear();
        self.at = None;
    }

    /// Up and Down go through the rows, Enter chooses one or the only one that is shown
    /// (`PeerListContent::submitted`), and Backspace in an empty search takes out the last one.
    fn keys(&mut self, ctx: &Context, list: &[PeerRef]) {
        let key = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let shown = || list.iter().filter(|peer| matches(peer, &self.query));
        if self.query.is_empty() && key(Key::Backspace) {
            if self.chosen.pop().is_none()
                && let Some((_, on)) = &mut self.special
            {
                *on = false;
            }
            return;
        }
        let steps = i32::from(key(Key::ArrowDown)) - i32::from(key(Key::ArrowUp));
        if steps != 0 {
            let last = shown().count().checked_sub(1);
            let now = self.at.and_then(|id| shown().position(|p| p.id == id));
            let next = match (now, last) {
                (_, None) => None,
                (None, _) => (steps > 0).then_some(0),
                (Some(at), Some(last)) => {
                    at.checked_add_signed(steps as isize).map(|at| at.min(last))
                }
            };
            self.at = next.and_then(|at| shown().nth(at)).map(|peer| peer.id);
            self.scrolls = self.at.is_some();
        }
        if key(Key::Enter) {
            let only = || {
                let mut shown = shown();
                shown.next().filter(|_| shown.next().is_none())
            };
            let peer = self
                .at
                .map_or_else(only, |id| shown().find(|peer| peer.id == id));
            if let Some(id) = peer.map(|peer| peer.id) {
                self.toggle(id);
            }
        }
    }

    /// Draws the box. `list` is everybody who can be chosen; `more` has the names of those among the
    /// chosen who are not in it.
    pub fn show(
        &mut self,
        ctx: &Context,
        look: &PickerLook<'_>,
        list: &[PeerRef],
        more: &[PeerRef],
        colors: &dyn Colors,
    ) -> Picked {
        let count = self.chosen.len();
        let modal = SettingsBox::new(look.id, look.title.clone())
            .additional(if count > 0 {
                count.to_string()
            } else {
                String::new()
            })
            .button(BoxButton::new(look.done.clone()).busy(look.busy))
            .button(BoxButton::new(tr::lng_cancel()))
            .enter_is_for_body();
        let this = std::cell::RefCell::new(self);
        let pressed = modal.show(
            ctx,
            colors,
            |ui| {
                super::work::lock_fields(ui, look.busy);
                let mut this = this.borrow_mut();
                if !look.busy {
                    this.keys(ui.ctx(), list);
                }
                this.show_chips(ui, look.id, list, more, colors);
                let id = format!("{}_search", look.id);
                let before = this.query.clone();
                search_field(ui, &id, &mut this.query, colors);
                if this.query != before {
                    this.at = None;
                }
                super::boxes::box_error(ui, look.error, colors);
            },
            |ui| {
                super::work::lock_fields(ui, look.busy);
                this.borrow_mut().show_rows(ui, list, colors);
            },
        );
        match pressed {
            Pressed::Button(0) => Picked::Saved,
            pressed if pressed.closes(1) => Picked::Cancelled,
            _ => Picked::Nothing,
        }
    }

    /// Who is chosen (`Ui::MultiSelect`): a click takes somebody out.
    fn show_chips(
        &mut self,
        ui: &mut Ui,
        id: &str,
        list: &[PeerRef],
        more: &[PeerRef],
        colors: &dyn Colors,
    ) {
        let special = self.special.filter(|(_, on)| *on).map(|(kind, _)| kind);
        if special.is_none() && self.chosen.is_empty() {
            return;
        }
        let mut taken_out = None;
        let mut special_out = false;
        let id = format!("{id}_chips");
        let style = tg_ui::stand_in::ScrollAreaStyle::solid(colors);
        TgScrollArea::new(&id, style)
            .max_height(CHIPS_HEIGHT)
            .fit_content(true)
            .show(ui, |ui| {
                let place = ui.available_rect_before_wrap();
                let place = place.shrink2(Vec2::new(16.0, 0.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                        if let Some(kind) = special {
                            let photo = |ui: &Ui, rect| kind.paint(ui, rect, colors);
                            special_out = chip(ui, &kind.name(), photo, colors);
                        }
                        for id in &self.chosen {
                            let peer = list.iter().chain(more).find(|peer| peer.id == *id);
                            let deleted;
                            let peer = if let Some(peer) = peer {
                                peer
                            } else {
                                deleted = unknown_person(*id);
                                &deleted
                            };
                            let photo = |ui: &Ui, rect| paint_photo(ui, rect, peer, colors);
                            if chip(ui, &peer.name, photo, colors) {
                                taken_out = Some(*id);
                            }
                        }
                    });
                });
                ui.add_space(4.0);
            });
        if let Some(id) = taken_out {
            self.toggle(id);
        }
        if let Some((_, on)) = &mut self.special {
            *on &= !special_out;
        }
    }

    fn show_rows(&mut self, ui: &mut Ui, list: &[PeerRef], colors: &dyn Colors) {
        let shown: Vec<&PeerRef> = list
            .iter()
            .filter(|peer| matches(peer, &self.query))
            .collect();
        if let Some((kind, on)) = self.special
            && self.query.trim().is_empty()
        {
            subsection_title(ui, &tr::lng_edit_privacy_user_types(), colors);
            let photo = |ui: &Ui, rect| kind.paint(ui, rect, colors);
            let mark = RowMark::Check(on);
            let clicked = list_row(ui, &kind.name(), &kind.status(), photo, mark, false, colors);
            if clicked.is_some() {
                self.special = Some((kind, !on));
            }
            subsection_title(ui, &tr::lng_edit_privacy_users_and_groups(), colors);
        }
        if shown.is_empty() {
            let text = if self.query.trim().is_empty() {
                tr::lng_bot_no_chats()
            } else {
                tr::lng_blocked_list_not_found()
            };
            empty_line(ui, &text, colors);
            return;
        }
        let at = self.at.filter(|_| std::mem::take(&mut self.scrolls));
        if let Some(at) = at.and_then(|id| shown.iter().position(|peer| peer.id == id)) {
            let top = ui.cursor().top() + at as f32 * row_height();
            let size = Vec2::new(ui.available_width(), row_height());
            ui.scroll_to_rect(
                Rect::from_min_size(Pos2::new(ui.cursor().left(), top), size),
                None,
            );
        }
        visible_rows(
            ui,
            shown.len(),
            |n| shown[n].id,
            |ui, number| {
                let peer = shown[number];
                let mark = RowMark::Check(self.chosen.contains(&peer.id));
                if person_row(ui, peer, None, mark, self.at == Some(peer.id), colors).is_some() {
                    self.toggle(peer.id);
                }
            },
        );
    }
}

/// Somebody of whom only the number is known.
#[must_use]
pub fn unknown_person(id: i64) -> PeerRef {
    PeerRef {
        id,
        name: tr::lng_deleted(),
        username: String::new(),
        subtitle: String::new(),
        is_group_or_channel: false,
    }
}

fn chip(ui: &mut Ui, name: &str, photo: impl FnOnce(&Ui, Rect), colors: &dyn Colors) -> bool {
    let font = font_id_from_style(st::normal_font);
    let color = colors.color("windowFg");
    let galley = elided(ui, name, font, color, 120.0);
    let size = Vec2::new(CHIP_HEIGHT + galley.size().x + 16.0, CHIP_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    // Told apart from the row of the same person.
    let label = format!("{name} ×");
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    let is_over = response.hovered() || response.has_focus();
    let round = CornerRadius::same((CHIP_HEIGHT * 0.5) as u8);
    ui.painter()
        .rect_filled(rect, round, colors.color("contactsBgOver"));
    let place = Rect::from_min_size(rect.min, Vec2::splat(CHIP_HEIGHT));
    if is_over {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        let (fill, line) = (
            colors.color("windowBgActive"),
            colors.color("windowFgActive"),
        );
        ui.painter()
            .circle_filled(place.center(), CHIP_HEIGHT * 0.5, fill);
        let cross = place.shrink(CHIP_HEIGHT * 0.32);
        let stroke = egui::Stroke::new(1.5, line);
        ui.painter()
            .line_segment([cross.left_top(), cross.right_bottom()], stroke);
        ui.painter()
            .line_segment([cross.right_top(), cross.left_bottom()], stroke);
    } else {
        photo(ui, place);
    }
    let at = Pos2::new(place.right() + 6.0, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(at, galley, color);
    response.clicked()
}
