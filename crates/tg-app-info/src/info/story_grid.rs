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
use crate::info::peer_gifts::{Drag, scroll_at_edge};
use crate::info::story_acts::StoryAct;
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
        font_id_from_style(st::box_text_font),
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
#[derive(Debug, Clone, PartialEq)]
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
    /// "Share Album".
    Share(i32),
    /// The albums can be dragged from now on, or not any more.
    Reorder(bool),
    /// An album was dropped at another place.
    Dropped(Drag),
}

/// What can be done with the albums.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct AlbumRights {
    pub edit: bool,
    /// There are stories for an album.
    pub add: bool,
    /// The profile has a link.
    pub share: bool,
    /// They are dragged now.
    pub reorder: bool,
}

/// The tabs `All Stories`, the albums and `+Add Album` on their divider (`refreshAlbumsTabs`). They
/// scroll sideways when there is no room.
pub(super) fn album_tabs(
    ui: &mut Ui,
    albums: &[ProfileStoryAlbum],
    selected: Option<i32>,
    can: AlbumRights,
    drag: &mut Option<Drag>,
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
    if can.add {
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
            let widths: Vec<f32> = galleys.iter().map(tab_width).collect();
            let first = area.left() + (content - full) / 2.0;
            // "All Stories" stays the first one.
            let of_tab = |at: usize| at.checked_sub(1).filter(|at| *at < albums.len());
            let now = drag.filter(|_| can.reorder);
            let place = |at: usize| match (now, of_tab(at)) {
                (Some(drag), Some(album)) => drag.place_of(album) + 1,
                _ => at,
            };
            for (at, ((tab, text), galley)) in tabs.iter().zip(galleys).enumerate() {
                let size = Vec2::new(widths[at], height - 2.0 * MARGIN.y);
                let before = (0..widths.len()).filter(|other| place(*other) < place(at));
                let mut x = first + before.map(|other| widths[other] + SKIP).sum::<f32>();
                let dragged = of_tab(at).filter(|_| can.reorder);
                if let Some(drag) = now.filter(|drag| Some(drag.from) == dragged)
                    && let Some(pointer) = ui.ctx().pointer_latest_pos()
                {
                    x = pointer.x - drag.grip.x;
                }
                let rect = Rect::from_min_size(Pos2::new(x, area.top() + MARGIN.y), size);
                let is_active = match tab {
                    Tab::All => selected.is_none(),
                    Tab::Album(id) => selected == Some(*id),
                    Tab::Add => false,
                };
                let id = ui.make_persistent_id(("own_album_tab", text));
                let sense = if dragged.is_some() {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                };
                let resp = ui
                    .interact(rect, id, sense)
                    .on_hover_cursor(CursorIcon::PointingHand);
                resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, is_active, text));
                if let Some(from) = dragged {
                    if resp.drag_started()
                        && let Some(pressed) = ui.input(|i| i.pointer.press_origin())
                    {
                        let grip = pressed - rect.min;
                        *drag = Some(Drag {
                            from,
                            to: from,
                            grip,
                        });
                    }
                    if resp.dragged()
                        && let Some(drag) = drag.as_mut()
                        && let Some(pointer) = resp.interact_pointer_pos()
                    {
                        // Past the middle of another tab, in the order they had before.
                        let middle = |other: usize| {
                            let left = widths[..=other].iter().map(|w| w + SKIP).sum::<f32>();
                            first + left + widths[other + 1] / 2.0
                        };
                        let moved = pointer.x - drag.grip.x + size.x / 2.0;
                        let all = 0..albums.len();
                        let before = all.clone().filter(|o| *o < from && middle(*o) > moved);
                        let after = all.filter(|o| *o > from && middle(*o) < moved);
                        drag.to = from - before.count() + after.count();
                    }
                    if resp.drag_stopped() {
                        action = drag.take().map(AlbumTabsAction::Dropped);
                    }
                }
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
                    && (can.edit || can.share)
                {
                    resp.context_menu(|ui| {
                        let mut item = |text: String, what: AlbumTabsAction| {
                            if ui.button(text).clicked() {
                                action = Some(what);
                                ui.close();
                            }
                        };
                        if can.reorder {
                            let end = AlbumTabsAction::Reorder(false);
                            item(tr::lng_gift_collection_reorder_exit(), end);
                            return;
                        }
                        if can.edit {
                            let add = AlbumTabsAction::AddStories(*id);
                            item(tr::lng_stories_album_add_button(), add);
                        }
                        if can.share {
                            item(tr::lng_stories_album_share(), AlbumTabsAction::Share(*id));
                        }
                        if can.edit {
                            item(tr::lng_stories_album_edit(), AlbumTabsAction::Rename(*id));
                            if albums.len() > 1 {
                                let begin = AlbumTabsAction::Reorder(true);
                                item(tr::lng_gift_collection_reorder(), begin);
                            }
                            item(tr::lng_stories_album_delete(), AlbumTabsAction::Delete(*id));
                        }
                    });
                }
            }
        });
    action
}

/// The lines of the menu of a story.
type StoryMenu<'a> = dyn Fn(&ProfileStoryItem) -> Vec<(StoryAct, String)> + 'a;

/// What else than a click there is in a grid of stories.
#[derive(Default)]
pub(super) struct GridWith<'a> {
    /// The marked ones; each has a mark then.
    pub chosen: Option<&'a BTreeSet<i32>>,
    /// The lines of the menu of a story.
    pub menu: Option<&'a StoryMenu<'a>>,
    /// Stories can be dragged.
    pub drag: Option<&'a mut Option<Drag>>,
}

/// What happened in the grid.
#[derive(Default)]
pub(super) struct GridOut {
    /// The clicked story.
    pub clicked: Option<i32>,
    /// A line of the menu of a story.
    pub act: Option<(StoryAct, i32)>,
    /// A story was dropped at another place.
    pub dropped: Option<Drag>,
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
    let with = GridWith {
        chosen,
        ..GridWith::default()
    };
    story_grid_with(ui, peer_id, stories, with, backend, colors).clicked
}

pub(super) fn story_grid_with(
    ui: &mut Ui,
    peer_id: PeerId,
    stories: &[ProfileStoryItem],
    with: GridWith<'_>,
    backend: &dyn InfoBackend,
    colors: &dyn Colors,
) -> GridOut {
    // `infoMediaSkip`, `infoMediaMinGridSize` of the grid of photos; a story is higher than wide.
    const SKIP: f32 = 2.0;
    const COLUMNS: usize = 3;
    let GridWith {
        chosen,
        menu,
        mut drag,
    } = with;
    let mut out = GridOut::default();
    let width = ui.available_width();
    let cell = ((width - SKIP * (COLUMNS as f32 + 1.0)) / COLUMNS as f32).max(40.0);
    let size = Vec2::new(cell, (cell * 1.42).round());
    let step = size + Vec2::splat(SKIP);
    let rows = stories.len().div_ceil(COLUMNS);
    let (area, _) = ui.allocate_exact_size(Vec2::new(width, rows as f32 * step.y), Sense::hover());
    let slot = |place: usize| {
        let (row, column) = ((place / COLUMNS) as f32, (place % COLUMNS) as f32);
        let corner = area.min + Vec2::new(SKIP + column * step.x, row * step.y);
        Rect::from_min_size(corner, size)
    };
    let now = drag.as_ref().and_then(|drag| **drag);
    // The dragged one last: it lies over the others.
    let others = (0..stories.len()).filter(|index| now.is_none_or(|drag| drag.from != *index));
    let order: Vec<usize> = others.chain(now.map(|drag| drag.from)).collect();
    for index in order {
        let Some(story) = stories.get(index) else {
            continue;
        };
        let mut tile = slot(now.map_or(index, |drag| drag.place_of(index)));
        if let Some(drag) = now.filter(|drag| drag.from == index) {
            if let Some(pointer) = ui.ctx().pointer_latest_pos() {
                tile = Rect::from_min_size(pointer - drag.grip, size);
            }
        } else if !ui.is_rect_visible(tile) {
            continue;
        }
        let id = ui.make_persistent_id(("profile_story_tile", peer_id.0, story.id));
        let sense = if drag.is_some() {
            Sense::click_and_drag()
        } else {
            Sense::click()
        };
        let resp = ui
            .interact(tile, id, sense)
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
            out.clicked = Some(story.id);
        }
        if let Some(menu) = menu {
            resp.context_menu(|ui| {
                for (act, text) in menu(story) {
                    if ui.button(text).clicked() {
                        out.act = Some((act, story.id));
                        ui.close();
                    }
                }
            });
        }
        let Some(state) = drag.as_deref_mut() else {
            continue;
        };
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(pressed) = ui.input(|i| i.pointer.press_origin())
        {
            let grip = pressed - tile.min;
            *state = Some(Drag {
                from: index,
                to: index,
                grip,
            });
        }
        if let Some(drag) = state.as_mut().filter(|_| resp.dragged())
            && let Some(pointer) = resp.interact_pointer_pos()
        {
            let over = (0..stories.len()).find(|place| slot(*place).expand(SKIP).contains(pointer));
            drag.to = over.unwrap_or(drag.to);
            scroll_at_edge(ui, pointer);
        }
        if resp.drag_stopped() {
            out.dropped = state.take();
        }
    }
    out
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
