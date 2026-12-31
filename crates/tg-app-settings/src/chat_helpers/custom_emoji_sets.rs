//! The sets of custom emoji in the emoji panel: their grids under the Unicode ones, their icons in
//! the footer, and those that fit a search.
//!
//! Port of the custom part of `EmojiListWidget` (`chat_helpers/emoji_list_widget.cpp`:
//! `refreshCustom`, `appendPremiumSearchResults`, `fillIcons`) and of the scrolled icons of
//! `StickersListFooter` (`chat_helpers/stickers_list_footer.cpp`).
//!
//! Until the picture of an emoji is there, the usual emoji it stands for is drawn faintly: no cell
//! is empty.

use std::sync::Arc;

use egui::{Color32, CornerRadius, CursorIcon, Id, Rect, Role, Sense, Ui, Vec2, WidgetInfo};
use tg_app_core::chat_helpers::backend::{ChatHelpersBackend, CustomEmojiSet, CustomEmojiTile};
use tg_app_core::stand_in::theme::Palette;
use tg_emoji::EmojiTextureCache;
use tg_ui::custom_emoji::{CustomEmojiPaintContext, paint_registered_custom_emoji};
use tg_ui::tg_style::st;

use super::emoji_list_widget::{EmojiListEvent, theme_color};

/// `kCustomSearchLimit`.
const SEARCH_LIMIT: usize = 256;
/// How visible the usual emoji is while the custom one loads.
const LOADING_ALPHA: f32 = 0.35;

/// How the grid is laid out: like the one of the Unicode emoji.
#[derive(Debug, Clone, Copy)]
pub(super) struct Grid {
    pub columns: usize,
    pub cell: Vec2,
    pub left: f32,
    pub draw: f32,
}

/// The sets with what is shown of them.
#[derive(Debug, Default)]
pub struct CustomEmojiSets {
    version: Option<u64>,
    sets: Arc<Vec<CustomEmojiSet>>,
    /// The set at the top of the list.
    pub(super) active: Option<u64>,
    /// The set a click in the footer leads to.
    pub(super) scroll_to: Option<u64>,
    found: Found,
}

/// The custom emoji for the usual ones a search found last.
#[derive(Debug, Default)]
struct Found {
    /// These usual ones.
    of: Vec<String>,
    tiles: Vec<CustomEmojiTile>,
}

impl CustomEmojiSets {
    /// Reads the sets again when something of them changed.
    pub(super) fn refresh(&mut self, backend: &dyn ChatHelpersBackend) {
        let version = backend.stickers_version();
        if self.version == Some(version) {
            return;
        }
        self.sets = Arc::new(backend.custom_emoji_sets());
        self.version = Some(version);
        self.found = Default::default();
    }

    pub(super) fn sets(&self) -> Arc<Vec<CustomEmojiSet>> {
        Arc::clone(&self.sets)
    }

    /// The custom emoji that stand for one of `emoji`, the found usual ones, in their order. More of
    /// them are found for the same words when the keywords of a language arrive.
    pub(super) fn matching(&mut self, emoji: &[String]) -> Vec<CustomEmojiTile> {
        if self.found.of != emoji {
            let plain = |text: &str| text.replace('\u{fe0f}', "");
            let mut tiles = Vec::new();
            for wanted in emoji.iter().map(|text| plain(text)) {
                let all = self.sets.iter().flat_map(|set| set.emoji.iter());
                tiles.extend(all.filter(|tile| plain(&tile.emoji) == wanted).cloned());
                if tiles.len() >= SEARCH_LIMIT {
                    tiles.truncate(SEARCH_LIMIT);
                    break;
                }
            }
            self.found = Found {
                of: emoji.to_vec(),
                tiles,
            };
        }
        self.found.tiles.clone()
    }

    /// The name of a set over its grid. Returns where it is.
    pub(super) fn show_title(ui: &mut Ui, set: &CustomEmojiSet, palette: &Palette) -> Rect {
        let pan = &st::default_emoji_pan;
        let size = Vec2::new(ui.available_width().max(120.0), pan.header.0 as f32);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let left = (pan.header_left.0 - pan.margin.left.0 - pan.padding.left.0).max(0) as f32;
        let color = theme_color(ui.ctx(), "emojiPanHeaderFg", palette.window_sub_text_fg);
        let at = rect.min + Vec2::new(left, pan.header_top.0 as f32);
        let title = if set.is_premium_only {
            format!("\u{1f512} {}", set.title)
        } else {
            set.title.clone()
        };
        let room = rect.right() - at.x;
        super::paint_set_title(
            ui.painter(),
            at,
            &title,
            room,
            rect.top(),
            set.is_own,
            color,
        );
        rect
    }

    /// Paints `tiles`; only the rows on screen are drawn, and only their pictures are asked for.
    pub(super) fn show_grid(
        ui: &mut Ui,
        salt: u64,
        tiles: &[CustomEmojiTile],
        grid: Grid,
        backend: &dyn ChatHelpersBackend,
        emoji_cache: &mut EmojiTextureCache,
        palette: &Palette,
    ) -> Option<EmojiListEvent> {
        let rows = tiles.len().div_ceil(grid.columns);
        let size = Vec2::new(ui.available_width(), rows as f32 * grid.cell.y);
        let (all, _) = ui.allocate_exact_size(size, Sense::hover());
        let clip = ui.clip_rect();
        if !all.intersects(clip) {
            return None;
        }
        let row_at = |y: f32| ((y - all.top()) / grid.cell.y).max(0.0);
        let first = row_at(clip.top()).floor() as usize;
        let last = (row_at(clip.bottom()).ceil() as usize).min(rows);
        let shown = first * grid.columns..(last * grid.columns).min(tiles.len());
        let mut chosen = None;
        let mut missing = Vec::new();
        let time = ui.input(|i| i.time);
        for index in shown {
            let tile = &tiles[index];
            let (row, column) = (index / grid.columns, index % grid.columns);
            let corner = Vec2::new(
                grid.left + column as f32 * grid.cell.x,
                row as f32 * grid.cell.y,
            );
            let cell = Rect::from_min_size(all.min + corner, grid.cell);
            let id = Id::unique(("tg_custom_emoji_cell", salt, index));
            let resp = ui.interact(cell, id, Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &tile.emoji));
            if resp.hovered() {
                let area = Vec2::new(
                    st::emoji_pan_area.width.0 as f32,
                    st::emoji_pan_area.height.0 as f32,
                );
                ui.painter().rect_filled(
                    Rect::from_center_size(cell.center(), area),
                    CornerRadius::same(st::emoji_pan_radius.0 as u8),
                    theme_color(ui.ctx(), "emojiPanHover", palette.window_bg_over),
                );
            }
            let picture = Rect::from_center_size(cell.center(), Vec2::splat(grid.draw));
            if !paint_custom(ui, tile.document_id, picture, time, palette) {
                missing.push(tile.document_id);
                let usual = tg_text::emoji::find_emoji(&tile.emoji, 0);
                if let Some((usual, _)) = usual {
                    let faint = Color32::WHITE.gamma_multiply(LOADING_ALPHA);
                    emoji_cache.paint_emoji(ui.painter(), ui.ctx(), usual, picture, faint);
                } else {
                    let color = palette.window_sub_text_fg.gamma_multiply(LOADING_ALPHA);
                    ui.painter()
                        .circle_filled(picture.center(), grid.draw / 2.0, color);
                }
            }
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                chosen = Some(EmojiListEvent::CustomChosen(tile.clone()));
            }
        }
        if !missing.is_empty() {
            backend.want_custom_emoji(&missing);
        }
        chosen
    }
}

/// Paints a custom emoji that is loaded.
pub(super) fn paint_custom(
    ui: &Ui,
    document_id: u64,
    rect: Rect,
    time: f64,
    palette: &Palette,
) -> bool {
    let look = CustomEmojiPaintContext::playing(time, palette.window_fg);
    paint_registered_custom_emoji(ui.ctx(), ui.painter(), &document_id.to_string(), rect, look)
}

/// The scrolled part of a footer: the wheel and dragging move the icons
/// (`StickersListFooter::wheelEvent`, `mouseMoveEvent`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct FooterScroll {
    offset: f32,
}

impl FooterScroll {
    /// Moves the icons, `wide` in all, that are shown in `view`. Returns how far they are moved.
    pub(super) fn follow(&mut self, ui: &Ui, view: Rect, wide: f32) -> f32 {
        if ui.rect_contains_pointer(view) {
            let moved = ui.input(|i| {
                let wheel = i.smooth_scroll_delta;
                let drag = if i.pointer.is_decidedly_dragging() {
                    i.pointer.delta().x
                } else {
                    0.0
                };
                wheel.x + wheel.y + drag
            });
            self.offset -= moved;
        }
        self.offset = self.offset.clamp(0.0, (wide - view.width()).max(0.0));
        self.offset
    }

    /// Brings the icon at `left..right` into a view `width` wide.
    pub(super) fn reveal(&mut self, left: f32, right: f32, width: f32) {
        self.offset = self.offset.clamp((right - width).max(0.0), left.max(0.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(document_id: u64, emoji: &str) -> CustomEmojiTile {
        CustomEmojiTile {
            document_id,
            emoji: emoji.to_owned(),
            is_locked: false,
        }
    }

    #[test]
    fn a_search_finds_the_custom_emoji_that_stand_for_the_found_ones() {
        let set = |id, emoji: Vec<CustomEmojiTile>| CustomEmojiSet {
            id,
            title: "Set".to_owned(),
            is_own: false,
            icon: None,
            is_premium_only: false,
            emoji: emoji.into(),
        };
        let mut sets = CustomEmojiSets {
            sets: Arc::new(vec![
                set(1, vec![tile(11, "\u{2764}"), tile(12, "\u{1f431}")]),
                set(2, vec![tile(21, "\u{2764}\u{fe0f}")]),
            ]),
            ..CustomEmojiSets::default()
        };
        let wanted = ["\u{1f431}".to_owned(), "\u{2764}\u{fe0f}".to_owned()];
        // The keywords are not all here yet.
        let found = sets.matching(&wanted[..1]);
        assert_eq!(found.len(), 1);
        let found = sets.matching(&wanted);
        let ids: Vec<_> = found.iter().map(|tile| tile.document_id).collect();
        assert_eq!(ids, [12, 11, 21], "in the order of the usual ones");
        assert!(sets.matching(&["\u{1f436}".to_owned()]).is_empty());
    }

    #[test]
    fn the_icon_that_is_active_comes_into_view() {
        let mut scroll = FooterScroll::default();
        scroll.reveal(400.0, 440.0, 300.0);
        assert_eq!(scroll.offset, 140.0);
        scroll.reveal(200.0, 240.0, 300.0);
        assert_eq!(scroll.offset, 140.0, "it is there already");
        scroll.reveal(40.0, 80.0, 300.0);
        assert_eq!(scroll.offset, 40.0);
    }
}
