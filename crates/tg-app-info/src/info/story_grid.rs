//! Stories in a profile: the tabs with the albums, the grid, choosing stories for an album, and the
//! button under them (`info/stories/info_stories_inner_widget.cpp`, `ui/controls/sub_tabs.cpp`).

use std::collections::BTreeSet;

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Role, Sense, Stroke, Ui, Vec2,
    WidgetInfo,
};
use tg_app_core::stand_in::types::PeerId;
use tg_lang::tr;
use tg_ui::fonts::{family_regular, family_semibold, font_id_from_style};
use tg_ui::icons::paint_style_icon;
use tg_ui::stand_in::Colors;
use tg_ui::style::px;
use tg_ui::tg_style::st;
use tg_ui::theme::ColorsResolver;

use crate::info::backend::{InfoBackend, ProfileStoryAlbum, ProfileStoryItem, STILL_LOADING};
use crate::info::media::shared_media_thumb_texture;
use crate::info::values::format_duration;

/// The room a list note takes.
const NOTE_HEIGHT: f32 = 64.0;

/// What a list says while it is on its way, or when it did not come.
pub(super) fn list_note(ui: &mut Ui, why: &str, failed: &str, colors: &dyn Colors) {
    let text = if why == STILL_LOADING {
        tr::lng_contacts_loading()
    } else {
        format!("{failed}\nTrying again soon.")
    };
    centered_note(ui, &text, colors);
}

/// A grey text in the middle (`st::giftListAbout`).
pub(super) fn centered_note(ui: &mut Ui, text: &str, colors: &dyn Colors) {
    let width = ui.available_width();
    let galley = ui.painter().layout(
        text.to_owned(),
        font_id_from_style(st::normal_font),
        colors.color("windowSubTextFg"),
        (width - 24.0).max(60.0),
    );
    let height = NOTE_HEIGHT.max(galley.size().y + 48.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    let at = rect.center() - galley.size() / 2.0;
    ui.painter().galley(at, galley, Color32::PLACEHOLDER);
}

/// What was clicked in the tabs over the stories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AlbumTabsAction {
    /// Show this album, or all stories.
    Select(Option<i32>),
    /// "+Add Album".
    Add,
    /// "Edit Name" of an album.
    Rename(i32),
    /// "Delete Album".
    Delete(i32),
    /// "Add Stories" to an album.
    AddStories(i32),
}

/// The tabs `All Stories`, the albums and `+Add Album` on their divider (`refreshAlbumsTabs`). They
/// scroll sideways when there is no room. `can_add`: there are stories for an album.
pub(super) fn album_tabs(
    ui: &mut Ui,
    albums: &[ProfileStoryAlbum],
    selected: Option<i32>,
    can_edit: bool,
    can_add: bool,
    colors: &dyn Colors,
) -> Option<AlbumTabsAction> {
    // `giftBoxTabsMargin`, `giftBoxTabPadding`, `giftBoxTabSkip`.
    const MARGIN: Vec2 = Vec2::new(20.0, 11.0);
    const PADDING: Vec2 = Vec2::new(8.0, 2.0);
    const SKIP: f32 = 2.0;
    enum Tab {
        All,
        Album(i32),
        Add,
    }
    let mut tabs = Vec::new();
    if !albums.is_empty() {
        tabs.push((Tab::All, tr::lng_stories_album_all()));
        let album = |album: &ProfileStoryAlbum| (Tab::Album(album.album_id), album.title.clone());
        tabs.extend(albums.iter().map(album));
    }
    if can_add {
        tabs.push((Tab::Add, format!("+{}", tr::lng_stories_album_add())));
    }
    let width = ui.available_width();
    let height = if tabs.is_empty() { 8.0 } else { 46.0 };
    let (bar, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    ui.painter()
        .rect_filled(bar, CornerRadius::ZERO, colors.color("boxDividerBg"));
    if tabs.is_empty() {
        return None;
    }
    let font = font_id_from_style(st::semibold_font);
    let galleys: Vec<_> = tabs
        .iter()
        .map(|(_, text)| {
            ui.painter()
                .layout_no_wrap(text.clone(), font.clone(), Color32::PLACEHOLDER)
        })
        .collect();
    let tab_width = |galley: &std::sync::Arc<egui::Galley>| galley.size().x + 2.0 * PADDING.x;
    let full: f32 = galleys.iter().map(|g| tab_width(g) + SKIP).sum::<f32>() - SKIP;
    let mut action = None;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bar));
    egui::ScrollArea::horizontal()
        .id_salt("own_album_tabs")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            let content = (full + 2.0 * MARGIN.x).max(width);
            let (area, _) = ui.allocate_exact_size(Vec2::new(content, height), Sense::hover());
            let mut x = area.left() + (content - full) / 2.0;
            for ((tab, text), galley) in tabs.iter().zip(galleys) {
                let size = Vec2::new(tab_width(&galley), height - 2.0 * MARGIN.y);
                let rect = Rect::from_min_size(Pos2::new(x, area.top() + MARGIN.y), size);
                x += size.x + SKIP;
                let is_active = match tab {
                    Tab::All => selected.is_none(),
                    Tab::Album(id) => selected == Some(*id),
                    Tab::Add => false,
                };
                let id = ui.make_persistent_id(("own_album_tab", text));
                let resp = ui
                    .interact(rect, id, Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, is_active, text));
                let ink = if is_active || resp.hovered() {
                    colors.color("windowBoldFg")
                } else {
                    colors.color("windowSubTextFg")
                };
                if is_active {
                    let radius = CornerRadius::same((size.y / 2.0) as u8);
                    ui.painter()
                        .rect_filled(rect, radius, colors.color("windowBgRipple"));
                }
                let at = rect.center() - galley.size() / 2.0;
                ui.painter().galley(at, galley, ink);
                if resp.clicked() {
                    action = Some(match tab {
                        Tab::All => AlbumTabsAction::Select(None),
                        Tab::Album(id) => AlbumTabsAction::Select(Some(*id)),
                        Tab::Add => AlbumTabsAction::Add,
                    });
                }
                if let Tab::Album(id) = tab
                    && can_edit
                {
                    resp.context_menu(|ui| {
                        let mut item = |text: String, what: AlbumTabsAction| {
                            if ui.button(text).clicked() {
                                action = Some(what);
                                ui.close();
                            }
                        };
                        let add = AlbumTabsAction::AddStories(*id);
                        item(tr::lng_stories_album_add_button(), add);
                        item(tr::lng_stories_album_edit(), AlbumTabsAction::Rename(*id));
                        item(tr::lng_stories_album_delete(), AlbumTabsAction::Delete(*id));
                    });
                }
            }
        });
    action
}

/// The grid of stories. With `chosen` a click marks a story, else it opens it: the clicked one is
/// returned.
pub(super) fn story_grid(
    ui: &mut Ui,
    peer_id: PeerId,
    stories: &[ProfileStoryItem],
    chosen: Option<&BTreeSet<i32>>,
    backend: &dyn InfoBackend,
    colors: &dyn Colors,
) -> Option<i32> {
    // `infoMediaSkip`, `infoMediaMinGridSize` of the grid of photos; a story is higher than wide.
    const SKIP: f32 = 2.0;
    const COLUMNS: usize = 3;
    let width = ui.available_width();
    let cell = ((width - SKIP * (COLUMNS as f32 + 1.0)) / COLUMNS as f32).max(40.0);
    let size = Vec2::new(cell, (cell * 1.42).round());
    let mut clicked = None;
    for row in stories.chunks(COLUMNS) {
        let (line, _) = ui.allocate_exact_size(Vec2::new(width, size.y + SKIP), Sense::hover());
        if !ui.is_rect_visible(line) {
            continue;
        }
        for (column, story) in row.iter().enumerate() {
            let left = line.left() + SKIP + column as f32 * (cell + SKIP);
            let tile = Rect::from_min_size(Pos2::new(left, line.top()), size);
            let id = ui.make_persistent_id(("profile_story_tile", peer_id.0, story.id));
            let resp = ui
                .interact(tile, id, Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let name = if story.caption.is_empty() {
                format!("Story #{}", story.id)
            } else {
                format!("Story #{}: {}", story.id, story.caption)
            };
            let is_chosen = chosen.map(|chosen| chosen.contains(&story.id));
            resp.widget_info(|| match is_chosen {
                Some(on) => WidgetInfo::selected(Role::CheckBox, true, on, &name),
                None => WidgetInfo::labeled(Role::Button, true, &name),
            });
            paint_story(ui, tile, peer_id, story, backend, colors);
            if let Some(on) = is_chosen {
                paint_mark(ui, tile, on, colors);
            } else if resp.hovered() {
                let over = Color32::from_white_alpha(16);
                ui.painter().rect_filled(tile, CornerRadius::ZERO, over);
            }
            if resp.clicked() {
                clicked = Some(story.id);
            }
        }
    }
    clicked
}

fn paint_story(
    ui: &Ui,
    tile: Rect,
    peer_id: PeerId,
    story: &ProfileStoryItem,
    backend: &dyn InfoBackend,
    colors: &dyn Colors,
) {
    let [r, g, b] = story.preview_rgb;
    let painter = ui.painter().with_clip_rect(tile.intersect(ui.clip_rect()));
    painter.rect_filled(tile, CornerRadius::ZERO, Color32::from_rgb(r, g, b));
    let thumb = backend.story_thumb(peer_id, story.id);
    if let Some((texture, square)) = shared_media_thumb_texture(ui.ctx(), story.id, &thumb) {
        // The texture is cut to a square: the middle of it fills the height.
        let part = square.width() * tile.width() / tile.height();
        let uv = Rect::from_center_size(square.center(), Vec2::new(part, square.height()));
        painter.image(texture, tile, uv, Color32::WHITE);
    }
    let white = Color32::WHITE;
    if story.is_video {
        let length = format_duration(story.duration_secs);
        let font = FontId::new(11.0, family_regular());
        let galley = painter.layout_no_wrap(length, font, white);
        let at = tile.right_top() + Vec2::new(-galley.size().x - 9.0, 5.0);
        let badge = Rect::from_min_size(at, galley.size()).expand2(Vec2::new(5.0, 1.0));
        painter.rect_filled(badge, CornerRadius::same(8), Color32::from_black_alpha(110));
        painter.galley(at, galley, white);
    }
    if story.pinned {
        let at = tile.left_top() + Vec2::splat(12.0);
        let area = Rect::from_center_size(at, Vec2::splat(16.0));
        let resolver = ColorsResolver(colors);
        paint_style_icon(
            &painter,
            area,
            st::dialogs_pinned_icon.icon,
            &resolver,
            Some(white),
        );
    }
    if story.views_count > 0 {
        let line = Rect::from_min_max(tile.left_bottom() - Vec2::new(0.0, 22.0), tile.max);
        painter.rect_filled(line, CornerRadius::ZERO, Color32::from_black_alpha(90));
        painter.text(
            line.left_center() + Vec2::new(7.0, 0.0),
            Align2::LEFT_CENTER,
            tr::lng_stories_views(i64::from(story.views_count)),
            FontId::new(11.0, family_regular()),
            white,
        );
    }
}

/// The round mark of a story that can be chosen.
fn paint_mark(ui: &Ui, tile: Rect, on: bool, colors: &dyn Colors) {
    let center = tile.right_top() + Vec2::new(-15.0, 15.0);
    let painter = ui.painter();
    let white = Color32::WHITE;
    if on {
        painter.rect_filled(tile, CornerRadius::ZERO, Color32::from_black_alpha(60));
        painter.circle_filled(center, 10.0, colors.color("windowBgActive"));
        let tick = [(-4.5, 0.0), (-1.5, 3.5), (5.0, -3.5)];
        let points = tick.map(|(x, y)| center + Vec2::new(x, y)).to_vec();
        painter.add(egui::Shape::line(points, Stroke::new(1.8, white)));
    } else {
        painter.circle_filled(center, 10.0, Color32::from_black_alpha(60));
    }
    painter.circle_stroke(center, 10.0, Stroke::new(1.5, white));
}

/// The button over the end of the list (`Widget::setupBottomButton`): it comes into view near the
/// end, `st::storiesBottomButtonRevealAfter`. Returns whether it was clicked.
pub(super) fn bottom_button(
    ui: &Ui,
    area: Rect,
    text: &str,
    is_near: bool,
    colors: &dyn Colors,
) -> bool {
    let id = egui::Id::unique("own_profile_bottom_button");
    let shown = ui.ctx().animate_bool_with_time(id, is_near, 0.15);
    if shown <= 0.0 {
        return false;
    }
    let font = FontId::new(
        font_id_from_style(st::semibold_font).size,
        family_semibold(),
    );
    let ink = colors.color("activeButtonFg");
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, ink);
    let style = &st::stories_bottom_button;
    let icon = 24.0;
    // `width: -40px`: the text and 20 px at each side.
    let size = Vec2::new(galley.size().x + icon + 40.0, px(style.height));
    let halo = px(st::stories_bottom_button_halo);
    let bottom = px(st::stories_bottom_button_bottom) + halo + 6.0;
    let hidden = (1.0 - shown) * (size.y + bottom + halo);
    let rect = Rect::from_min_size(
        Pos2::new(
            area.center().x - size.x / 2.0,
            area.bottom() - bottom - size.y + hidden,
        ),
        size,
    );
    let painter = ui.painter().with_clip_rect(area);
    let round = |rect: Rect| CornerRadius::same((rect.height() / 2.0).min(255.0) as u8);
    let island = rect.expand(halo);
    for (grow, alpha) in [(4.0, 8), (2.5, 12), (1.0, 18)] {
        let shadow = island.translate(Vec2::new(0.0, 2.0)).expand(grow);
        painter.rect_filled(shadow, round(shadow), Color32::from_black_alpha(alpha));
    }
    painter.rect_filled(island, round(island), colors.color("windowBg"));
    let resp = ui
        .interact(rect, id.with("click"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    let back = if resp.hovered() {
        "activeButtonBgOver"
    } else {
        "activeButtonBg"
    };
    painter.rect_filled(rect, round(rect), colors.color(back));
    let icon_at = Pos2::new(rect.left() + 20.0 + icon / 2.0 - 3.0, rect.center().y);
    paint_style_icon(
        &painter,
        Rect::from_center_size(icon_at, Vec2::splat(icon)),
        st::stories_add_post_icon.icon,
        &ColorsResolver(colors),
        Some(ink),
    );
    let text_at = Pos2::new(
        rect.left() + 20.0 + icon,
        rect.center().y - galley.size().y / 2.0,
    );
    painter.galley(text_at, galley, ink);
    resp.clicked()
}
