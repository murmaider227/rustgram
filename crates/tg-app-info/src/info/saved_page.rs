//! The page of Saved Messages (`Info::Memento::Default` of the own account:
//! `info/saved/info_saved_sublists_widget.cpp`, `tabs/adapters/info_profile_tab_chats.cpp`): shared
//! media, tags and the saved chats. Nothing about the person is here: that is "My Profile".

use egui::{
    Align2, CornerRadius, CursorIcon, FontId, Pos2, Rect, Role, Sense, Ui, Vec2, WidgetInfo,
};
use tg_app_core::history::backend::ListState;
use tg_app_core::info::own_profile::{SavedChatRow, SavedChats, SavedTag};
use tg_app_core::stand_in::types::PeerId;
use tg_lang::tr;
use tg_ui::fonts::{family_regular, font_id_from_style};
use tg_ui::stand_in::Colors;
use tg_ui::tg_style::st;
use tg_ui::userpic::EmptyUserpic;
use tg_ui::widgets::labels::divider_bar;

use crate::info::actions::{INFO_SECTION_SKIP, ProfileActionsView};
use crate::info::backend::{InfoBackend, STILL_LOADING, SharedMediaCounts};
use crate::info::story_grid::{centered_note, list_note};
use crate::info::wrap_widget::{InfoWrapEvent, InfoWrapWidget};

/// `st::defaultDialogRow`: height, photo and the left edge of the text.
const ROW_HEIGHT: f32 = 62.0;
const PHOTO: f32 = 46.0;
const TEXT_LEFT: f32 = 68.0;

/// The line under the title (`SavedChatsCountStatus`).
pub(super) fn status(chats: &SavedChats) -> String {
    match (chats.total, chats.state) {
        (Some(count), _) => tr::lng_filters_chats_count(i64::try_from(count).unwrap_or(0)),
        (None, ListState::Ready) => {
            tr::lng_filters_chats_count(i64::try_from(chats.rows.len()).unwrap_or(0))
        }
        (None, _) => tr::lng_contacts_loading(),
    }
}

impl InfoWrapWidget {
    pub(super) fn show_saved_messages(
        &mut self,
        ui: &mut Ui,
        peer_id: PeerId,
        query: &str,
        backend: &mut dyn InfoBackend,
        colors: &dyn Colors,
        events: &mut Vec<InfoWrapEvent>,
    ) {
        ui.spacing_mut().item_spacing.y = 0.0;
        backend.want_media_counts(peer_id);
        let chats = backend.saved_chats(peer_id);
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            let mut action = None;
            // Without media the rows are hidden with the skips around them (`MultiSlideTracker`).
            let peer = backend.peer_profile(peer_id);
            let has_media = peer
                .as_ref()
                .is_some_and(|peer| peer.media_counts != SharedMediaCounts::default());
            if let Some(peer) = peer.filter(|_| has_media) {
                ui.add_space(INFO_SECTION_SKIP);
                ProfileActionsView::show_media_counts(ui, &peer, colors, &mut action);
            }
            if let Some(action) = action
                && let Some(peer) = backend.peer_profile(peer_id)
            {
                self.handle_profile_action(action, &peer, backend, events);
            }
            let tags = backend.saved_tags(peer_id);
            if !tags.is_empty() {
                if let Some(tag) = show_tags(ui, &tags, colors) {
                    events.push(InfoWrapEvent::SearchSavedTag(tag));
                }
                ui.add_space(INFO_SECTION_SKIP);
            } else if has_media {
                ui.add_space(INFO_SECTION_SKIP);
            }
            divider_bar(ui, 8.0, colors);
            ui.add_space(INFO_SECTION_SKIP);
        }
        let fits = |chat: &&SavedChatRow| {
            query.is_empty()
                || chat.title.to_lowercase().contains(&query)
                || chat.preview.to_lowercase().contains(&query)
        };
        let rows: Vec<&SavedChatRow> = chats.rows.iter().filter(fits).collect();
        for chat in &rows {
            if chat_row(ui, chat, colors) {
                events.push(InfoWrapEvent::OpenSavedChat {
                    peer_id,
                    chat: chat.peer_id,
                });
            }
        }
        match chats.state {
            ListState::Loading => list_note(ui, STILL_LOADING, "", colors),
            ListState::Failed => {
                list_note(ui, "", "The saved chats could not be loaded.", colors);
            }
            ListState::Ready if rows.is_empty() && query.is_empty() => {
                centered_note(ui, &tr::lng_no_saved_sublists(), colors);
            }
            ListState::Ready if rows.is_empty() => {
                centered_note(ui, &tr::lng_search_tab_no_results(), colors);
            }
            ListState::Ready => {}
        }
        // `setLoadMoreCallback`.
        if ui.cursor().min.y < ui.clip_rect().bottom() + 2.0 * ROW_HEIGHT {
            backend.load_more_saved_chats(peer_id);
        }
        ui.add_space(INFO_SECTION_SKIP);
    }
}

/// The tags; a click looks for the messages with one (`dialogs_search_tags.cpp`). Returns it.
fn show_tags(ui: &mut Ui, tags: &[SavedTag], colors: &dyn Colors) -> Option<String> {
    let mut clicked = None;
    ui.add_space(6.0);
    let sides = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(17, 0));
    let row = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        for tag in tags {
            let custom = tag.emoji.strip_prefix("custom:");
            let custom = custom.and_then(|id| id.parse::<u64>().ok());
            let name = match (&tag.title, custom) {
                (Some(title), _) => title.clone(),
                (None, _) => String::new(),
            };
            let emoji = custom.map_or(tag.emoji.as_str(), |_| "");
            let text = [emoji, &name, &tag.count.to_string()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let font = FontId::new(12.0, family_regular());
            let ink = colors.color("windowSubTextFg");
            let galley = ui.painter().layout_no_wrap(text.clone(), font, ink);
            let icon = if custom.is_some() { 20.0 } else { 0.0 };
            let size = Vec2::new(galley.size().x + icon + 20.0, 24.0);
            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Tag {text}")));
            let back = if resp.hovered() {
                "windowBgRipple"
            } else {
                "windowBgOver"
            };
            // `dialogsSearchTagBg`: a label with a point at its right side.
            let round = CornerRadius::same(6);
            ui.painter().rect_filled(rect, round, colors.color(back));
            let mut left = rect.left() + 8.0;
            if let Some(id) = custom {
                let at =
                    Rect::from_min_size(Pos2::new(left - 2.0, rect.top() + 3.0), Vec2::splat(18.0));
                crate::dialogs::emoji_status::paint_status(
                    ui.painter(),
                    ui.scope_id().with(("saved_tag", id)),
                    id,
                    at,
                    ink,
                    0.0,
                    crate::dialogs::emoji_status::StatusLoops::Forever,
                );
                left += icon;
            }
            let hole = Pos2::new(rect.right() - 7.0, rect.center().y);
            let through = colors.color("windowBg");
            ui.painter().circle_filled(hole, 2.0, through);
            let at = Pos2::new(left, rect.center().y - galley.size().y / 2.0);
            ui.painter().galley(at, galley, ink);
            if resp.clicked() {
                clicked = Some(tag.emoji.clone());
            }
        }
    };
    sides.show(ui, |ui| ui.horizontal_wrapped(row));
    clicked
}

/// `EmptyUserpic::PaintMyNotes`.
fn paint_my_notes(ui: &Ui, photo: Rect, colors: &dyn Colors) {
    let top = colors.color("historyPeerSavedMessagesBg");
    let bottom = colors.color("historyPeerSavedMessagesBg2");
    tg_ui::userpic::paint_vertical_gradient_circle(ui.painter(), photo, top, bottom);
    tg_ui::icons::paint_style_icon(
        ui.painter(),
        photo,
        st::dialogs_my_notes_userpic,
        &tg_ui::theme::ColorsResolver(colors),
        Some(egui::Color32::WHITE),
    );
}

/// One saved chat (`Dialogs::Ui::RowPainter` of a sublist). Returns whether it was clicked.
fn chat_row(ui: &mut Ui, chat: &SavedChatRow, colors: &dyn Colors) -> bool {
    let size = Vec2::new(ui.available_width(), ROW_HEIGHT);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let title = if chat.is_my_notes {
        tr::lng_my_notes()
    } else {
        chat.title.clone()
    };
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &title));
    if !ui.is_rect_visible(rect) {
        return resp.clicked();
    }
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if resp.hovered() {
        let over = colors.color("dialogsBgOver");
        ui.painter().rect_filled(rect, CornerRadius::ZERO, over);
    }
    let photo = Rect::from_min_size(rect.min + Vec2::new(10.0, 8.0), Vec2::splat(PHOTO));
    if chat.is_my_notes {
        paint_my_notes(ui, photo, colors);
    } else {
        let index = (chat.peer_id.bare() % 7) as u8;
        EmptyUserpic::for_color_index(index, &title, colors).paint_circle_or_photo(
            ui.painter(),
            photo,
            chat.peer_id.0,
        );
    }
    let small = FontId::new(
        font_id_from_style(st::dialogs_date_font).size,
        family_regular(),
    );
    let grey = colors.color("dialogsDateFg");
    let right = rect.right() - 10.0;
    let date = Pos2::new(right, rect.top() + 11.0);
    let date = ui
        .painter()
        .text(date, Align2::RIGHT_TOP, &chat.date, small, grey);
    let line = |top: f32, till: f32| {
        Rect::from_min_max(
            Pos2::new(rect.left() + TEXT_LEFT, rect.top() + top),
            Pos2::new(till.max(rect.left() + TEXT_LEFT), rect.top() + top + 22.0),
        )
    };
    let text = |area: Rect, text: &str, font: FontId, ink: egui::Color32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, ink);
        job.wrap = egui::text::TextWrapping::truncate_at_width(area.width());
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(area.min, galley, ink);
    };
    let name_font = font_id_from_style(st::semibold_font);
    let name_ink = colors.color("dialogsNameFg");
    text(line(10.0, date.left() - 6.0), &title, name_font, name_ink);
    let preview_font = font_id_from_style(st::dialogs_text_font);
    let preview_ink = colors.color("dialogsTextFg");
    let pin = if chat.is_pinned { 24.0 } else { 0.0 };
    let preview = chat.preview.replace('\n', " ");
    text(line(34.0, right - pin), &preview, preview_font, preview_ink);
    if chat.is_pinned {
        let area =
            Rect::from_center_size(Pos2::new(right - 8.0, rect.top() + 42.0), Vec2::splat(18.0));
        let resolver = tg_ui::theme::ColorsResolver(colors);
        let icon = st::dialogs_pinned_icon.icon;
        tg_ui::icons::paint_style_icon(ui.painter(), area, icon, &resolver, None);
    }
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_under_the_title_counts_or_says_that_it_loads() {
        let chats = |total, state| SavedChats {
            rows: Vec::new(),
            total,
            state,
        };
        assert_eq!(status(&chats(None, ListState::Loading)), "Loading...");
        assert_eq!(status(&chats(Some(7), ListState::Loading)), "7 chats");
        assert_eq!(status(&chats(Some(1), ListState::Ready)), "1 chat");
        assert_eq!(status(&chats(None, ListState::Ready)), "0 chats");
    }
}
