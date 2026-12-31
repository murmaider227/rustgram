//! GIFs picker widget with mosaic grid layout, inline-bot GIF search hook,
//! animated multi-frame previews, saved GIFs toggling, and category footer.
//!
//! Port origin: `Telegram/SourceFiles/chat_helpers/gifs_list_widget.h`,
//! `Telegram/SourceFiles/chat_helpers/gifs_list_widget.cpp`, and `layout/layout_mosaic.cpp`.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Id, Key, Margin, Pos2, Rect, ScrollArea, Sense,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
};
use tg_chat::DocumentId;
use tg_emoji::EmojiTextureCache;
use tg_lang::tr;
use tg_ui::style::{PopupMenuStyle, ToggleStyle};
use tg_ui::tg_style::st;
use tg_ui::widgets::menu::{MenuItem, PopupMenuState};

use crate::chat_helpers::backend::{ChatHelpersBackend, GifCategory, GifItem, StickerMedia};
use crate::chat_helpers::custom_emoji_sets::FooterScroll;
use crate::chat_helpers::emoji_list_widget::{
    EMOJI_FOOTER_HEIGHT, MoodGroup, MoodIconCache, footer_slot_rect, list_rect_below_search,
    paint_footer_background, paint_footer_icon, paint_footer_selection, render_tabbed_search,
};
use crate::chat_helpers::paint_helper_icon;
use crate::chat_helpers::stickers_list_widget::{
    StickerMediaCache, fit_rect_keep_aspect, paint_clock_icon,
};
use tg_app_core::stand_in::theme::Palette;

/// List padding of the GIFs mosaic (`gifsPadding`).
fn gifs_padding() -> Margin {
    let p = &st::gifs_padding;
    Margin {
        left: p.left.0 as i8,
        right: p.right.0 as i8,
        top: p.top.0 as i8,
        bottom: p.bottom.0 as i8,
    }
}

/// Gap between mosaic tiles (`inlineResultsSkip = 2px`).
pub const MOSAIC_GAP: f32 = 2.0;
/// Target row height for the GIF mosaic grid.
pub const MOSAIC_TARGET_ROW_HEIGHT: f32 = 90.0;

/// Single laid-out mosaic tile rectangle paired with its item index.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MosaicTile {
    /// Index into the input items slice.
    pub index: usize,
    /// Tile rectangle relative to `(0, 0)` of the mosaic grid.
    pub rect: Rect,
}

/// Computes a balanced multi-row mosaic layout filling `available_width` with `MOSAIC_GAP` spacing,
/// matching tdesktop's `Mosaic::Layout::Layout` row-justification algorithm.
#[must_use]
pub fn layout_mosaic_rows(
    items: &[GifItem],
    available_width: f32,
    target_row_height: f32,
) -> (Vec<MosaicTile>, f32) {
    let width = available_width.max(120.0);
    let mut tiles = Vec::with_capacity(items.len());
    let mut y = 0.0f32;
    let mut i = 0usize;

    while i < items.len() {
        let mut row_end = i;
        let mut aspect_sum = 0.0f32;
        while row_end < items.len() {
            let item = &items[row_end];
            let aspect = (item.width.max(1) as f32 / item.height.max(1) as f32).clamp(0.55, 2.2);
            let next_count = (row_end - i + 1) as f32;
            let gaps = (next_count - 1.0) * MOSAIC_GAP;
            let row_w_at_target = (aspect_sum + aspect) * target_row_height + gaps;
            aspect_sum += aspect;
            row_end += 1;
            if row_w_at_target >= width * 0.92 || (row_end - i) >= 3 {
                break;
            }
        }

        let count = row_end - i;
        let gaps = ((count.saturating_sub(1)) as f32) * MOSAIC_GAP;
        let is_last_sparse =
            row_end == items.len() && aspect_sum * target_row_height + gaps < width * 0.72;
        let row_h = if is_last_sparse {
            target_row_height
        } else {
            ((width - gaps) / aspect_sum.max(0.1)).clamp(64.0, 126.0)
        };

        let mut x = 0.0f32;
        for (offset, item) in items[i..row_end].iter().enumerate() {
            let idx = i + offset;
            let aspect = (item.width.max(1) as f32 / item.height.max(1) as f32).clamp(0.55, 2.2);
            let tile_w = if !is_last_sparse && idx + 1 == row_end {
                (width - x).max(32.0)
            } else {
                (aspect * row_h).round()
            };
            tiles.push(MosaicTile {
                index: idx,
                rect: Rect::from_min_size(Pos2::new(x, y), Vec2::new(tile_w, row_h)),
            });
            x += tile_w + MOSAIC_GAP;
        }
        y += row_h + MOSAIC_GAP;
        i = row_end;
    }

    (tiles, (y - MOSAIC_GAP).max(0.0))
}

/// Events emitted by [`GifsListWidget::show`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GifsListEvent {
    /// User chose a GIF to send.
    Chosen {
        /// Selected GIF document ID.
        gif_id: DocumentId,
        /// Display title of the GIF.
        title: String,
    },
}

struct GifTextureSlot {
    last_frame: usize,
    texture: TextureHandle,
}

/// Stateful GIFs tab widget (`GifsListWidget`).
pub struct GifsListWidget {
    search_query: String,
    active_category_id: String,
    category_query: String,
    active_group: Option<usize>,
    mood_icons: MoodIconCache,
    focused_index: Option<usize>,
    /// The menu of a GIF, and of which.
    menu: PopupMenuState,
    menu_of: Option<DocumentId>,
    textures: HashMap<DocumentId, GifTextureSlot>,
    /// The stickers of the categories.
    category_icons: StickerMediaCache,
    footer_scroll: FooterScroll,
    /// What was read last, see [`Self::refresh`].
    read: Option<Arc<GifsRead>>,
    #[cfg(test)]
    reads: usize,
}

impl std::fmt::Debug for GifsListWidget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GifsListWidget")
            .field("search_query", &self.search_query)
            .field("active_category_id", &self.active_category_id)
            .field("focused_index", &self.focused_index)
            .field("cached_textures", &self.textures.len())
            .finish()
    }
}

/// See [`GifsListWidget::refresh`].
#[derive(Debug)]
struct GifsRead {
    version: u64,
    at: f64,
    /// The query and the category.
    shown: (String, String),
    items: Vec<GifItem>,
    categories: Vec<GifCategory>,
}

impl Default for GifsListWidget {
    fn default() -> Self {
        Self::new()
    }
}

impl GifsListWidget {
    #[cfg(test)]
    pub(super) const fn reads(&self) -> usize {
        self.reads
    }

    /// Creates a new [`GifsListWidget`] starting on the Saved/Recent GIFs category.
    #[must_use]
    pub fn new() -> Self {
        Self {
            search_query: String::new(),
            active_category_id: "recent".into(),
            category_query: String::new(),
            active_group: None,
            mood_icons: MoodIconCache::default(),
            focused_index: None,
            menu: PopupMenuState::new(),
            menu_of: None,
            textures: HashMap::new(),
            category_icons: StickerMediaCache::new(),
            footer_scroll: FooterScroll::default(),
            read: None,
            #[cfg(test)]
            reads: 0,
        }
    }

    /// [`Self::current_items`] and the footer, read again when something changed, after a click or
    /// a key, and once a second (`GifsListWidget::refreshSavedGifs` runs on a change).
    fn refresh(&mut self, ui: &Ui, backend: &dyn ChatHelpersBackend) -> Arc<GifsRead> {
        let (time, touched) = ui.input(|i| {
            let key = |event: &egui::Event| matches!(event, egui::Event::Key { pressed: true, .. });
            let touched = i.pointer.any_released() || i.events.iter().any(key);
            (i.time, touched)
        });
        let version = backend.stickers_version();
        let shown = (self.effective_query(), self.active_category_id.clone());
        if let Some(read) = &self.read
            && !touched
            && read.version == version
            && read.shown == shown
            && (0.0..1.0).contains(&(time - read.at))
        {
            return Arc::clone(read);
        }
        #[cfg(test)]
        {
            self.reads += 1;
        }
        let read = Arc::new(GifsRead {
            version,
            at: time,
            shown,
            items: self.current_items(backend),
            categories: backend.gif_categories(),
        });
        self.read = Some(Arc::clone(&read));
        read
    }

    /// Returns the active GIF search query.
    #[must_use]
    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    /// Sets the GIF search query programmatically (dispatched through the inline-bot query hook).
    pub fn set_search_query(&mut self, query: impl Into<String>) {
        self.search_query = query.into();
        self.active_group = None;
        self.focused_index = None;
    }

    /// Selects a footer category by id; its query is searched without filling the search field
    /// (tdesktop's footer sections search by emoji the same way).
    pub fn select_category(&mut self, category_id: &str, query: &str) {
        self.active_category_id = category_id.to_string();
        self.category_query = query.to_string();
        self.search_query.clear();
        self.active_group = None;
        self.focused_index = None;
    }

    /// Shows `groups` right of the search field, the ones of the emoji tab.
    pub fn set_mood_groups(&mut self, groups: &[MoodGroup]) {
        if self.mood_icons.groups() != groups && self.mood_icons.set_groups(groups.to_vec()) {
            self.active_group = None;
        }
    }

    /// Selects (or clears) an emoji group of the search row ([`Self::set_mood_groups`]).
    pub fn set_active_group(&mut self, group: Option<usize>) {
        self.active_group = group.filter(|&g| g < self.mood_icons.groups().len());
        self.search_query.clear();
        self.category_query.clear();
        self.active_category_id = if self.active_group.is_some() {
            "search".into()
        } else {
            "recent".into()
        };
        self.focused_index = None;
    }

    /// Returns the active footer category id (`"recent"` for saved GIFs).
    #[must_use]
    pub fn active_category_id(&self) -> &str {
        &self.active_category_id
    }

    fn effective_query(&self) -> String {
        let typed = self.search_query.trim();
        if !typed.is_empty() {
            return typed.to_owned();
        }
        if let Some(group) = self
            .active_group
            .and_then(|g| self.mood_icons.groups().get(g))
        {
            return group.icon.to_owned();
        }
        self.category_query.trim().to_owned()
    }

    /// Resolves the current list of GIFs to render (either saved GIFs or inline-bot search results).
    #[must_use]
    pub fn current_items(&self, backend: &dyn ChatHelpersBackend) -> Vec<GifItem> {
        let q = self.effective_query();
        if q.is_empty() && self.active_category_id == "recent" {
            backend.saved_gifs()
        } else {
            backend.search_gifs(&q)
        }
    }

    /// Escape clears the search; `false` when there is none.
    pub fn escape(&mut self) -> bool {
        let searches = !self.search_query.is_empty() || self.active_category_id != "recent";
        if searches {
            self.search_query.clear();
            self.category_query.clear();
            self.active_group = None;
            self.active_category_id = "recent".into();
            self.focused_index = None;
        }
        searches
    }

    /// Handles keyboard navigation (`Arrow` keys, `Enter`).
    pub fn handle_keyboard(
        &mut self,
        ctx: &egui::Context,
        backend: &dyn ChatHelpersBackend,
    ) -> (bool, Option<GifsListEvent>) {
        let left = ctx.input(|i| i.key_pressed(Key::ArrowLeft));
        let right = ctx.input(|i| i.key_pressed(Key::ArrowRight));
        let up = ctx.input(|i| i.key_pressed(Key::ArrowUp));
        let down = ctx.input(|i| i.key_pressed(Key::ArrowDown));
        let enter = ctx.input(|i| i.key_pressed(Key::Enter));

        if !(left || right || up || down || enter) {
            return (false, None);
        }

        let items = self.current_items(backend);
        if items.is_empty() {
            return (false, None);
        }
        let max_idx = items.len() - 1;

        if enter {
            if let Some(idx) = self.focused_index
                && let Some(item) = items.get(idx)
            {
                return (
                    true,
                    Some(GifsListEvent::Chosen {
                        gif_id: item.id,
                        title: item.title.clone(),
                    }),
                );
            }
            return (false, None);
        }

        let cur = self.focused_index.unwrap_or(0);
        let next = if right {
            (cur + 1).min(max_idx)
        } else if left {
            cur.saturating_sub(1)
        } else if down {
            (cur + 2).min(max_idx)
        } else if up {
            cur.saturating_sub(2)
        } else {
            cur
        };
        self.focused_index = Some(next);
        (true, None)
    }

    /// Renders the GIFs tab: `@gif` inline search bar, mosaic grid, animated previews, and footer.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        backend: &mut dyn ChatHelpersBackend,
        emoji_cache: &mut EmojiTextureCache,
        palette: &Palette,
    ) -> Option<GifsListEvent> {
        let mut event = None;
        let full_rect = ui.available_rect_before_wrap();
        let footer_rect = Rect::from_min_max(
            Pos2::new(full_rect.left(), full_rect.bottom() - EMOJI_FOOTER_HEIGHT),
            full_rect.max,
        );
        let body_rect = Rect::from_min_max(
            full_rect.min,
            Pos2::new(full_rect.right(), footer_rect.top()),
        );

        let time_secs = ui.input(|i| i.time);
        let mut any_visible = false;
        let mut menu_opens = None;

        let dark = ui.ctx().global_style().visuals.dark_mode;
        ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
            // 1. Search row (`TabbedSearch`); queries go to the inline GIF bot.
            let search = render_tabbed_search(
                ui,
                "tg_gifs_search_field",
                &mut self.search_query,
                self.active_group,
                &mut self.mood_icons,
                palette,
            );
            if search.changed {
                self.active_group = None;
                self.category_query.clear();
                if self.search_query.is_empty() {
                    self.active_category_id = "recent".into();
                } else {
                    self.active_category_id = "search".into();
                }
                self.focused_index = None;
            }
            if let Some(g) = search.group_clicked {
                let next = (self.active_group != Some(g)).then_some(g);
                self.set_active_group(next);
            }

            let read = self.refresh(ui, backend);
            let items = &read.items;

            // 2. Scrollable mosaic grid.
            let scroll_rect = list_rect_below_search(body_rect, &search);
            ui.scope_builder(egui::UiBuilder::new().max_rect(scroll_rect), |ui| {
                // tdesktop scroll bars overlay the list (`emojiScroll`), they take no width.
                ui.spacing_mut().scroll = egui::style::ScrollStyle::floating();
                ScrollArea::vertical()
                    .id_salt("tg_gifs_list_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        Frame::NONE.inner_margin(gifs_padding()).show(ui, |ui| {
                            let query = self.effective_query();
                            if items.is_empty() && backend.is_searching(&query) {
                                ui.add_space(28.0);
                                ui.vertical_centered(|ui| ui.spinner());
                            } else if items.is_empty() {
                                // `GifsListWidget::paintInlineResults`: the empty text is
                                // centered in the top two thirds of the list.
                                let empty_label = if self.effective_query().is_empty() {
                                    tr::lng_gifs_no_saved()
                                } else {
                                    tr::lng_inline_bot_no_results()
                                };
                                let font = FontId::proportional(13.0);
                                // The list starts under the tabs there, the search row is in it.
                                let area = Rect::from_min_size(
                                    body_rect.min,
                                    Vec2::new(
                                        body_rect.width(),
                                        body_rect.height() * 2.0 / 3.0 + 18.0,
                                    ),
                                );
                                ui.painter().text(
                                    area.center(),
                                    Align2::CENTER_CENTER,
                                    empty_label,
                                    font,
                                    palette.window_sub_text_fg,
                                );
                                return;
                            }

                            let avail_w = ui.available_width().max(120.0);
                            let (tiles, total_h) =
                                layout_mosaic_rows(items, avail_w, MOSAIC_TARGET_ROW_HEIGHT);
                            let (grid_rect, _) = ui.allocate_exact_size(
                                Vec2::new(avail_w, total_h.max(60.0)),
                                Sense::hover(),
                            );
                            let clip = ui.clip_rect();

                            for tile in tiles {
                                let screen_rect = tile.rect.translate(grid_rect.min.to_vec2());
                                if !screen_rect.intersects(clip) {
                                    continue;
                                }
                                any_visible = true;
                                let item = &items[tile.index];
                                let resp = ui.interact(
                                    screen_rect,
                                    ui.make_persistent_id(("tg_gif_tile", tile.index, item.id.0)),
                                    Sense::click(),
                                );

                                let frame_idx = ((time_secs * f64::from(item.fps)) as usize)
                                    % item.frame_count.max(1);
                                if let Some(tex_id) =
                                    self.frame_texture(ui.ctx(), item.id, frame_idx, backend)
                                {
                                    ui.painter().image(
                                        tex_id,
                                        screen_rect,
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                } else {
                                    ui.painter().rect_filled(
                                        screen_rect,
                                        CornerRadius::same(4),
                                        palette.input_bg,
                                    );
                                }

                                // Our own: the arrows choose a GIF, so it is seen which one.
                                if self.focused_index == Some(tile.index) {
                                    ui.painter().rect_stroke(
                                        screen_rect.shrink(1.0),
                                        CornerRadius::same(4),
                                        Stroke::new(2.0, palette.window_bg_active),
                                        StrokeKind::Inside,
                                    );
                                }
                                // `Gif::paint`: only a saved one has a button, while the
                                // pointer is over it.
                                let mut is_deleted = false;
                                if query.is_empty()
                                    && item.saved
                                    && ui.rect_contains_pointer(screen_rect)
                                {
                                    is_deleted = show_delete_button(ui, screen_rect, item.id, dark);
                                }
                                if is_deleted {
                                    backend.toggle_saved_gif(item.id);
                                }
                                if resp.secondary_clicked()
                                    && let Some(at) = resp.interact_pointer_pos()
                                {
                                    menu_opens = Some((item.id, at));
                                }

                                if !is_deleted && resp.clicked() {
                                    self.focused_index = None;
                                    event = Some(GifsListEvent::Chosen {
                                        gif_id: item.id,
                                        title: item.title.clone(),
                                    });
                                }
                            }
                        });
                    });
            });
        });

        if let Some((gif, at)) = menu_opens {
            self.open_menu(ui, gif, at, palette);
        }
        self.show_menu(ui, backend, palette);

        // 3. Bottom category footer.
        let read = self.refresh(ui, backend);
        self.paint_footer(ui, footer_rect, &read.categories, emoji_cache, palette);

        if any_visible {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(75));
        }

        event
    }

    fn open_menu(&mut self, ui: &Ui, gif: DocumentId, at: Pos2, palette: &Palette) {
        let style = PopupMenuStyle::from_tg(&st::popup_menu_with_icons, palette);
        self.menu.open_at(ui.ctx(), at, &style);
        self.menu_of = Some(gif);
    }

    /// `AddGifAction` in the menu of a GIF.
    fn show_menu(&mut self, ui: &Ui, backend: &mut dyn ChatHelpersBackend, palette: &Palette) {
        let Some(gif) = self.menu_of.filter(|_| self.menu.is_open()) else {
            return;
        };
        let icons = &st::default_compose_icons;
        let row = if backend.saved_gifs().iter().any(|saved| saved.id == gif) {
            MenuItem::action("gif", tr::lng_context_delete_gif())
                .with_style_icon(icons.menu_gif_remove)
        } else {
            MenuItem::action("gif", tr::lng_context_save_gif()).with_style_icon(icons.menu_gif_add)
        };
        let style = PopupMenuStyle::from_tg(&st::popup_menu_with_icons, palette);
        let toggle = ToggleStyle::default_toggle(palette);
        let id = Id::unique("tg_gif_menu");
        let chosen = self.menu.show(ui.ctx(), id, &[row], &style, &toggle);
        if chosen.is_some() {
            backend.toggle_saved_gif(gif);
        }
    }

    fn frame_texture(
        &mut self,
        ctx: &egui::Context,
        id: DocumentId,
        frame_idx: usize,
        backend: &dyn ChatHelpersBackend,
    ) -> Option<egui::TextureId> {
        if let Some(slot) = self.textures.get_mut(&id) {
            if slot.last_frame != frame_idx
                && let Some((w, h, rgba)) = backend.gif_frame_rgba(id, frame_idx)
            {
                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                slot.texture.set(img, TextureOptions::LINEAR);
                slot.last_frame = frame_idx;
            }
            return Some(slot.texture.id());
        }
        let (w, h, rgba) = backend.gif_frame_rgba(id, frame_idx)?;
        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
        let handle = ctx.load_texture(format!("tg_gif_{}", id.0), img, TextureOptions::LINEAR);
        let tex_id = handle.id();
        self.textures.insert(
            id,
            GifTextureSlot {
                last_frame: frame_idx,
                texture: handle,
            },
        );
        Some(tex_id)
    }

    fn paint_footer(
        &mut self,
        ui: &mut Ui,
        footer_rect: Rect,
        categories: &[crate::chat_helpers::backend::GifCategory],
        emoji_cache: &mut EmojiTextureCache,
        palette: &Palette,
    ) {
        // `StickersListFooter` without `stickersSettings`: left-aligned `iconWidth` slots, the
        // chosen one on a rounded square.
        paint_footer_background(ui, footer_rect, palette);
        let compose = &st::default_compose_icons;
        let view = footer_rect;
        let wide = footer_slot_rect(footer_rect, categories.len()).left() - view.left();
        let moved = self.footer_scroll.follow(ui, view, wide);
        let footer_rect = footer_rect.translate(Vec2::new(-moved, 0.0));
        let time = if tg_ui::anim::disabled() {
            0.0
        } else {
            ui.input(|i| i.time)
        };
        let unclipped = ui.clip_rect();
        ui.set_clip_rect(unclipped.intersect(view));
        for (idx, cat) in categories.iter().enumerate() {
            let slot_rect = footer_slot_rect(footer_rect, idx);
            if !slot_rect.intersects(view) {
                continue;
            }
            let resp = ui.interact(
                slot_rect.intersect(view),
                ui.make_persistent_id(("tg_gif_footer_cat", idx, &cat.id)),
                Sense::click(),
            );
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &cat.label));
            let active = self.active_group.is_none()
                && self.search_query.is_empty()
                && self.active_category_id == cat.id;
            if active {
                paint_footer_selection(ui, footer_rect, idx, idx);
            }

            if cat.emoji.is_empty() {
                let icon = if active {
                    compose.recent_active
                } else {
                    compose.recent
                };
                if !paint_footer_icon(ui, slot_rect, icon) {
                    paint_clock_icon(
                        ui.painter(),
                        slot_rect.center(),
                        7.5,
                        palette.window_sub_text_fg,
                    );
                }
            } else {
                // `StickersListFooter::IconFrameSize`; the usual emoji until its sticker is here.
                let icon_rect = Rect::from_center_size(slot_rect.center(), Vec2::splat(24.0));
                let sticker = tg_ui::animated_emoji::animated_emoji(&cat.emoji);
                let shown = sticker.and_then(|sticker| {
                    let json = || StickerMedia::LottieJson(sticker.json.to_string());
                    let id = DocumentId(sticker.id);
                    self.category_icons
                        .texture_with(ui.ctx(), id, time, |_| Some(json()))
                });
                if let Some((texture, size, _)) = shown {
                    ui.painter().image(
                        texture,
                        fit_rect_keep_aspect(icon_rect, size),
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    if !tg_ui::anim::disabled() {
                        let next = std::time::Duration::from_millis(33);
                        ui.ctx().request_repaint_after(next);
                    }
                } else {
                    emoji_cache.paint_emoji_str(
                        ui.painter(),
                        ui.ctx(),
                        &cat.emoji,
                        icon_rect.shrink(2.0),
                        Color32::WHITE,
                    );
                }
            }

            if resp.clicked() {
                self.select_category(&cat.id, &cat.query);
            }
        }
        ui.set_clip_rect(unclipped);
    }
}

/// The cross in the corner of a saved GIF (`_delete`); whether it was clicked.
fn show_delete_button(ui: &Ui, tile: Rect, gif: DocumentId, dark: bool) -> bool {
    let size = st::sticker_pan_delete_icon_bg.scaled_size();
    let size = size.map_or(Vec2::ZERO, |size| {
        Vec2::new(size.width as f32, size.height as f32)
    });
    let place = Rect::from_min_size(tile.right_top() - Vec2::new(size.x, 0.0), size);
    let id = ui.make_persistent_id(("tg_gif_delete_btn", gif.0));
    let response = ui.interact(place, id, Sense::click());
    response.widget_info(|| {
        let label = tr::lng_context_delete_gif();
        egui::WidgetInfo::labeled(egui::Role::Button, true, label)
    });
    let (back, cross) = if response.hovered() {
        (
            st::sticker_pan_delete_opacity_bg_over,
            st::sticker_pan_delete_opacity_fg_over,
        )
    } else {
        (
            st::sticker_pan_delete_opacity_bg,
            st::sticker_pan_delete_opacity_fg,
        )
    };
    for (icon, opacity) in [
        (st::sticker_pan_delete_icon_bg, back),
        (st::sticker_pan_delete_icon_fg, cross),
    ] {
        let mut painter = ui.painter().clone();
        painter.set_opacity(opacity as f32);
        paint_helper_icon(&painter, place, icon, dark, None);
    }
    response.clicked()
}

#[cfg(test)]
mod footer_tests {
    use egui_kittest::{Harness, kittest::Queryable as _};

    use super::*;
    use crate::chat_helpers::mock::MockChatHelpersBackend;

    /// A category searches by its emoji and leaves the search field empty.
    #[test]
    fn a_category_of_the_footer_finds_gifs_by_its_emoji() {
        let mut emoji = EmojiTextureCache::new();
        let mut backend = MockChatHelpersBackend::new();
        let state = GifsListWidget::new();
        let size = Vec2::new(345.0, 400.0);
        let mut harness = Harness::builder().with_size(size).build_ui_state(
            |ui, list: &mut GifsListWidget| {
                let palette = Palette::for_mode(tg_app_core::stand_in::theme::ThemeMode::Day);
                list.show(ui, &mut backend, &mut emoji, &palette);
            },
            state,
        );
        harness.step();
        assert_eq!(harness.state().active_category_id(), "recent");
        harness.get_by_label("\u{1f973}").click();
        harness.step();
        harness.step();
        assert_eq!(harness.state().active_category_id(), "\u{1f973}");
        assert_eq!(harness.state().effective_query(), "\u{1f973}");
        assert_eq!(harness.state().search_query(), "");
    }

    /// `Gif::paint` and `AddGifAction`: a cross for a saved one, and the menu for all.
    #[test]
    fn a_gif_is_saved_and_deleted_as_in_the_original() {
        struct State {
            list: GifsListWidget,
            backend: MockChatHelpersBackend,
            emoji: EmojiTextureCache,
            chosen: usize,
        }
        let state = State {
            list: GifsListWidget::new(),
            backend: MockChatHelpersBackend::new(),
            emoji: EmojiTextureCache::new(),
            chosen: 0,
        };
        let mut h = Harness::builder()
            .with_size(Vec2::new(345.0, 400.0))
            .with_context_setup(tg_ui::over::install)
            .build_ui_state(
                |ui, state: &mut State| {
                    let palette = Palette::for_mode(tg_app_core::stand_in::theme::ThemeMode::Day);
                    let State {
                        list,
                        backend,
                        emoji,
                        chosen,
                    } = state;
                    let event = list.show(ui, backend, emoji, &palette);
                    *chosen += usize::from(event.is_some());
                },
                state,
            );
        h.run_steps(3);
        let saved = |h: &Harness<'_, State>| h.state().backend.saved_gifs().len();
        let before = saved(&h);
        assert!(before > 1);
        let delete = tr::lng_context_delete_gif();
        assert!(h.query_by_label(&delete).is_none(), "no button at rest");
        let on_first = Pos2::new(40.0, 80.0);
        h.hover_at(on_first);
        h.run_steps(2);
        h.get_by_label(&delete).click();
        h.run_steps(3);
        assert_eq!(saved(&h), before - 1);
        assert_eq!(h.state().chosen, 0, "it was not sent");

        h.hover_at(on_first);
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: on_first,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.run_steps(1);
        }
        h.run_steps(30);
        assert!(h.state().list.menu.is_open());
        let rows = h.query_all_by_label(&delete);
        let row = rows.max_by(|a, b| a.rect().width().total_cmp(&b.rect().width()));
        row.expect("the row").click();
        h.run_steps(5);
        assert_eq!(saved(&h), before - 2);
        assert_eq!(h.state().chosen, 0);
    }
}
