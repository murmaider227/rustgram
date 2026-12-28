//! The part of the search in the list of chats that is about one chat: where it looks ("This
//! Topic", "This Chat", "My Messages"), from whom, and the jump to a date.
//!
//! Port of `Dialogs::ChatSearchIn` (`dialogs/ui/chat_search_in.cpp`),
//! `Widget::updateSearchFromVisibility`, `Widget::updateJumpToDateVisibility`
//! (`dialogs/dialogs_widget.cpp`) and `Dialogs::SearchFromBox` (`dialogs/dialogs_search_from_controllers.cpp`).

use egui::{
    Align2, CornerRadius, CursorIcon, Id, Pos2, Rect, Role, Sense, Stroke, TextEdit, Ui, Vec2,
    WidgetInfo,
};
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::Colors as _;
use tg_ui::tg_style::st;

use crate::dialogs::backend::{DialogPeerKind, DialogsBackend, SearchPlace};
use crate::dialogs::layout::DialogColors;
use crate::dialogs::search::{DialogsSearchState, SearchViewAction};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::PeerId;

/// `st::dialogsSearchTabs.height`.
const ROW: f32 = 33.0;
const BUTTON: f32 = 32.0;
const PICKER: Vec2 = Vec2::new(280.0, 340.0);
const PICKER_ROW: f32 = 44.0;

/// Where a search that began in a chat looks (`ChatSearchTab`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InChatScope {
    /// The topic, the comments or the saved chat that was open.
    Place,
    /// The whole chat.
    #[default]
    Chat,
    /// Every chat.
    Everywhere,
}

/// The chat a search began in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InChatSearch {
    /// The chat.
    pub peer: PeerId,
    /// The part of it that was open.
    pub place: Option<SearchPlace>,
    /// Where it looks.
    pub scope: InChatScope,
    /// Only messages of this person.
    pub from: Option<(PeerId, String)>,
    /// The filter of the open list of people.
    pub(crate) picker: Option<String>,
}

impl DialogsSearchState {
    /// Starts a search in `peer`, and in `place` when a part of the chat is open
    /// (`DefaultChatSearchTab`: the narrowest first).
    pub fn search_in(&mut self, peer: PeerId, place: Option<SearchPlace>) {
        self.reset();
        self.in_chat = Some(InChatSearch {
            peer,
            place,
            scope: if place.is_some() {
                InChatScope::Place
            } else {
                InChatScope::Chat
            },
            ..InChatSearch::default()
        });
        self.follow_scope();
    }

    /// The person whose messages are looked for.
    pub fn set_search_from(&mut self, from: Option<(PeerId, String)>) {
        if let Some(chat) = &mut self.in_chat {
            chat.from = from;
            chat.picker = None;
        }
        self.keyboard_index = None;
    }

    /// The part of the chat that is searched.
    #[must_use]
    pub fn search_place(&self) -> Option<SearchPlace> {
        self.place_and_sender().0
    }

    /// The place and the person of the next request.
    #[must_use]
    pub(crate) fn place_and_sender(&self) -> (Option<SearchPlace>, Option<PeerId>) {
        let Some(chat) = self.in_chat.as_ref().filter(|_| self.in_peer.is_some()) else {
            return (None, None);
        };
        let place = chat.place.filter(|_| chat.scope == InChatScope::Place);
        (place, chat.from.as_ref().map(|(peer, _)| *peer))
    }

    pub(crate) fn set_scope(&mut self, scope: InChatScope) {
        if let Some(chat) = &mut self.in_chat {
            chat.scope = scope;
        }
        self.keyboard_index = None;
        self.follow_scope();
    }

    fn follow_scope(&mut self) {
        let inside = self.in_chat.as_ref();
        self.in_peer = inside
            .filter(|chat| chat.scope != InChatScope::Everywhere)
            .map(|chat| chat.peer);
    }
}

fn chat_label(kind: Option<DialogPeerKind>) -> String {
    match kind {
        Some(DialogPeerKind::Group | DialogPeerKind::Forum) => tr::lng_search_tab_this_group(),
        Some(DialogPeerKind::Channel) => tr::lng_search_tab_this_channel(),
        _ => tr::lng_search_tab_this_chat(),
    }
}

/// Shows the row over the results. `None` action: nothing was clicked.
pub(crate) fn show_in_chat_header(
    ui: &mut Ui,
    query: &str,
    state: &mut DialogsSearchState,
    backend: &dyn DialogsBackend,
    palette: &Palette,
) -> Option<SearchViewAction> {
    let mut chat = state.in_chat.clone()?;
    let colors = DialogColors::new(palette);
    let kind = backend.dialog_by_peer(chat.peer).map(|row| row.kind);
    let mut action = None;
    let (_, row) = ui.allocate_space(Vec2::new(ui.available_width(), ROW));
    ui.painter().rect_filled(row, 0.0, colors.window_bg());
    let edge = Stroke::new(1.0, colors.divider());
    ui.painter().hline(row.x_range(), row.bottom() - 0.5, edge);

    // The buttons at the right.
    let mut right = row.right() - 6.0;
    let mut button = |ui: &mut Ui, icon, key: &str, label: String| {
        let center = Pos2::new(right - BUTTON / 2.0, row.center().y);
        let rect = Rect::from_center_size(center, Vec2::splat(BUTTON));
        right -= BUTTON;
        let resp = ui.interact(rect, Id::unique(("tg_search_in_chat", key)), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
        let color = if resp.hovered() {
            colors.active_text_fg()
        } else {
            colors.sub_text_fg()
        };
        tg_app_core::ui_icons::paint_style_tinted(ui.painter(), rect, icon, color);
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        (resp.on_hover_text(&label).clicked(), rect)
    };
    let inside = chat.scope != InChatScope::Everywhere;
    let of_group = matches!(kind, Some(DialogPeerKind::Group | DialogPeerKind::Forum));
    let mut under = None;
    if inside && of_group && chat.from.is_none() {
        let label = tr::lng_search_messages_from();
        let (clicked, rect) = button(ui, st::dialog_search_from.icon, "from", label);
        under = Some(rect);
        if clicked {
            chat.picker = match chat.picker {
                Some(_) => None,
                None => Some(String::new()),
            };
        }
    }
    if inside && query.trim().is_empty() {
        let label = tr::lng_sr_search_date();
        if button(ui, st::dialog_calendar.icon, "date", label).0 {
            action = Some(SearchViewAction::JumpToDate(chat.peer));
        }
    }

    // Where to look.
    let mut tabs = Vec::new();
    if let Some(place) = chat.place {
        let label = match place {
            SearchPlace::Thread(_) => tr::lng_search_tab_this_topic(),
            SearchPlace::Saved(_) => tr::lng_search_tab_this_chat(),
        };
        tabs.push((InChatScope::Place, label));
    }
    let saved = matches!(chat.place, Some(SearchPlace::Saved(_)));
    let whole = if saved {
        tr::lng_saved_messages()
    } else {
        chat_label(kind)
    };
    tabs.push((InChatScope::Chat, whole));
    tabs.push((InChatScope::Everywhere, tr::lng_search_tab_my_messages()));
    let font = font_id_from_style(st::semibold_font);
    let mut left = row.left() + 12.0;
    for (scope, label) in tabs {
        let active = chat.scope == scope;
        let color = if active {
            colors.active_text_fg()
        } else {
            colors.sub_text_fg()
        };
        let galley = ui
            .painter()
            .layout_no_wrap(label.clone(), font.clone(), color);
        let tab = Rect::from_min_size(
            Pos2::new(left, row.top()),
            Vec2::new(galley.size().x, row.height()),
        );
        if tab.right() > right {
            break;
        }
        let resp = ui.interact(
            tab.expand2(Vec2::new(6.0, 0.0)),
            Id::unique(("tg_search_in_chat_tab", scope as u8)),
            Sense::click(),
        );
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, active, &label));
        let at = Pos2::new(left, row.center().y - galley.size().y / 2.0);
        ui.painter().galley(at, galley, color);
        if active {
            let line = Rect::from_min_max(
                Pos2::new(tab.left(), row.bottom() - 3.0),
                Pos2::new(tab.right(), row.bottom()),
            );
            ui.painter().rect_filled(line, CornerRadius::same(2), color);
        }
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            chat.scope = scope;
        }
        left = tab.right() + 16.0;
    }

    // From whom.
    if let Some((_, name)) = chat.from.clone().filter(|_| inside) {
        ui.add_space(6.0);
        let label = tr::lng_dlg_search_from(&name);
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            if super::search::paint_search_scope_chip(ui, &label, palette) {
                chat.from = None;
            }
        });
    }

    if let (Some(filter), Some(under)) = (chat.picker.take(), under) {
        let over = tg_ui::over::Over::menu(ui.ctx(), "tg_search_from_picker");
        let people = backend.search_senders(chat.peer);
        let mut filter = filter;
        let (chosen, beside) = show_people(ui, under, &mut filter, &people, &colors);
        if chosen.is_some() {
            chat.from = chosen;
        } else if !over.back() && !over.beside(beside) {
            chat.picker = Some(filter);
        }
    }

    if state.in_chat.as_ref() != Some(&chat) {
        state.keyboard_index = None;
    }
    let scope = chat.scope;
    state.in_chat = Some(chat);
    state.set_scope_quietly(scope);
    action
}

impl DialogsSearchState {
    fn set_scope_quietly(&mut self, scope: InChatScope) {
        let selected = self.keyboard_index;
        self.set_scope(scope);
        self.keyboard_index = selected;
    }
}

type Person = (PeerId, String);

/// The list of people under the button (`SearchFromBox`).
fn show_people(
    ui: &Ui,
    under: Rect,
    filter: &mut String,
    people: &[Person],
    colors: &DialogColors<'_>,
) -> (Option<Person>, bool) {
    let needle = filter.to_lowercase();
    let shown: Vec<_> = people
        .iter()
        .filter(|(_, name)| needle.is_empty() || name.to_lowercase().contains(&needle))
        .collect();
    let screen = ui.ctx().content_rect().shrink(8.0);
    let left = (under.right() - PICKER.x).max(screen.left());
    let at = Pos2::new(left, under.bottom() + 2.0);
    let size = Vec2::new(PICKER.x, PICKER.y.min(screen.bottom() - at.y).max(120.0));
    let mut chosen = None;
    let area = egui::Area::new(Id::unique("tg_search_from_picker"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .show(ui.ctx(), |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::click());
            let edge = Stroke::new(1.0, colors.divider());
            ui.painter().rect(
                rect,
                CornerRadius::same(8),
                colors.window_bg(),
                edge,
                egui::StrokeKind::Inside,
            );
            let field = Rect::from_min_size(
                rect.min + Vec2::new(12.0, 10.0),
                Vec2::new(rect.width() - 24.0, 24.0),
            );
            let input = ui.put(
                field,
                TextEdit::singleline(filter)
                    .frame(egui::Frame::NONE)
                    .font(font_id_from_style(st::normal_font))
                    .hint_text(tr::lng_participant_filter()),
            );
            input.request_focus();
            let list = Rect::from_min_max(
                Pos2::new(rect.left(), field.bottom() + 8.0),
                rect.max - Vec2::splat(4.0),
            );
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(list));
            egui::ScrollArea::vertical()
                .id_salt("tg_search_from_people")
                .auto_shrink([false, false])
                .show_rows(&mut inner, PICKER_ROW, shown.len(), |ui, rows| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    for (peer, name) in shown.get(rows).unwrap_or_default() {
                        if person_row(ui, *peer, name, colors) {
                            chosen = Some((*peer, name.clone()));
                        }
                    }
                });
        });
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    if enter && let [only] = shown.as_slice() {
        chosen = Some((*only).clone());
    }
    let frame = area.response.rect.union(under);
    let beside = ui.input(|i| {
        i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !frame.contains(p))
    });
    (chosen, beside)
}

fn person_row(ui: &mut Ui, peer: PeerId, name: &str, colors: &DialogColors<'_>) -> bool {
    let size = Vec2::new(ui.available_width(), PICKER_ROW);
    let (row, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if resp.hovered() {
        ui.painter()
            .rect_filled(row, 0.0, colors.color("windowBgOver"));
    }
    let photo = Rect::from_center_size(
        Pos2::new(row.left() + 30.0, row.center().y),
        Vec2::splat(32.0),
    );
    let index = tg_ui::userpic::decide_color_index(peer.bare());
    tg_ui::userpic::EmptyUserpic::for_color_index(index, name, colors).paint_circle_or_photo(
        ui.painter(),
        photo,
        peer.0,
    );
    ui.painter()
        .with_clip_rect(row.shrink2(Vec2::new(8.0, 0.0)))
        .text(
            Pos2::new(row.left() + 56.0, row.center().y),
            Align2::LEFT_CENTER,
            name,
            font_id_from_style(st::semibold_font),
            colors.color("windowFg"),
        );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}
