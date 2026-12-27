//! The list of contacts behind "Contacts" in the main menu.
//!
//! Port origin: `PrepareContactsBox` (`boxes/contacts_box.cpp`) and `ContactsBoxController`
//! (`boxes/peer_list_controllers.cpp`).

use egui::{Align2, CursorIcon, Sense, Ui, Vec2};
use tg_app_core::stand_in::types::PeerId;
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::icons::paint_style_icon;
use tg_ui::layers::{BoxButton, BoxModal};
use tg_ui::stand_in::{Colors, InputFieldStyle};
use tg_ui::tg_style::st;
use tg_ui::theme::ColorsResolver;
use tg_ui::widgets::input_field::InputField;

use crate::boxes::peer_list::{peer_row, title_or_username_matches};
use crate::info::backend::{InfoBackend, PeerProfile};

/// State of the contact list (`BoxKind::Contacts`).
#[derive(Debug, Clone, Default)]
pub struct ContactsBoxState {
    /// What is typed into the search field.
    pub search_query: String,
    /// Sorted by name instead of by the time they were last seen (`SortMode::Alphabet`).
    pub by_name: bool,
    /// Whether the server was asked for the list since the box opened.
    requested: bool,
}

impl ContactsBoxState {
    /// Title and buttons of the box.
    #[must_use]
    pub fn to_modal(&self, id: &str) -> BoxModal {
        BoxModal::new(id, tr::lng_contacts_header())
            .width(st::box_wide_width.0 as f32 + 16.0)
            .add_button(BoxButton::default_btn("add", tr::lng_profile_add_contact()))
            .add_button(BoxButton::default_btn("close", tr::lng_close()))
    }

    /// The rows to show, in their order.
    #[must_use]
    pub fn rows(&self, backend: &dyn InfoBackend) -> Vec<PeerProfile> {
        let query = self.search_query.trim().to_lowercase();
        let mut rows = backend.contacts_by_last_seen();
        rows.retain(|peer| title_or_username_matches(peer, &query));
        if self.by_name {
            rows.sort_by_cached_key(|peer| peer.title.to_lowercase());
        }
        rows
    }

    /// Draws the search field and the rows; the contact that was clicked.
    pub fn show_body(
        &mut self,
        ui: &mut Ui,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
    ) -> Option<PeerId> {
        if !self.requested {
            self.requested = true;
            backend.request_contacts();
        }
        ui.horizontal(|ui| {
            let sort_size = 36.0;
            InputField::single_line(
                "contacts_search",
                &mut self.search_query,
                &tr::lng_dlg_filter(),
                InputFieldStyle::rounded_search(colors),
            )
            .width(ui.available_width() - sort_size - ui.spacing().item_spacing.x)
            .main_field()
            .show(ui);
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(sort_size), Sense::click());
            let icon = if self.by_name {
                st::contacts_sort_online_icon
            } else {
                st::contacts_sort_button.icon
            };
            let icon_rect = egui::Rect::from_center_size(rect.center(), Vec2::splat(24.0));
            paint_style_icon(ui.painter(), icon_rect, icon, &ColorsResolver(colors), None);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                self.by_name = !self.by_name;
            }
        });
        ui.add_space(8.0);

        let rows = self.rows(backend);
        if rows.is_empty() {
            let text = if !self.search_query.trim().is_empty() {
                tr::lng_blocked_list_not_found()
            } else if backend.contacts_loading() {
                tr::lng_contacts_loading()
            } else {
                tr::lng_contacts_not_found()
            };
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::hover());
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                text,
                font_id_from_style(st::normal_font),
                colors.color("windowSubTextFg"),
            );
            return None;
        }
        let mut clicked = None;
        for peer in &rows {
            if peer_row(ui, peer, None, colors) {
                clicked = Some(peer.id);
            }
        }
        clicked
    }
}
