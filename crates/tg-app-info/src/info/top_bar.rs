//! Top header bar for Info/Profile and Shared Media views.
//!
//! Port origin: `Telegram/SourceFiles/info/info_top_bar.h`,
//! `Telegram/SourceFiles/info/info_top_bar.cpp`,
//! and `Telegram/SourceFiles/info/info.style` (`infoTopBarHeight = 54px`).

use egui::{Align2, Color32, CursorIcon, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::icons::paint_style_icon;
use tg_ui::stand_in::{Colors, InputFieldStyle, PopupMenuStyle, ToggleStyle};
use tg_ui::tg_style::{Icon, st};
use tg_ui::theme::{ColorsResolver, resolve_color_ref};
use tg_ui::widgets::input_field::InputField;
use tg_ui::widgets::menu::{MenuItem, PopupMenuState};

use crate::info::strings;

/// Fixed pixel height of the Info top bar (`st::infoTopBarHeight` in `info.style`).
pub const INFO_TOP_BAR_HEIGHT: f32 = st::info_top_bar_height.0 as f32;

/// The height of the bar, in the layer `infoLayerTopBarHeight`.
pub(super) const fn top_bar_height(layer: bool) -> f32 {
    if layer {
        st::info_layer_top_bar_height.0 as f32
    } else {
        INFO_TOP_BAR_HEIGHT
    }
}

/// Events emitted by [`InfoTopBar::show`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopBarAction {
    /// Navigate back within the Info stack or parent section stack.
    Back,
    /// Close the third-column Info panel.
    Close,
    /// Open the Edit Peer Info / Edit Contact box.
    Edit,
    /// Forward currently selected shared media items.
    ForwardSelected,
    /// Delete currently selected shared media items.
    DeleteSelected,
    /// Cancel media multi-selection mode.
    CancelSelection,
    /// Triggered an item from the 3-dot overflow popup menu.
    MenuCommand(String),
}

/// Configuration passed into [`InfoTopBar::show`].
pub struct TopBarConfig<'a> {
    /// Primary title (e.g. `"User Info"`, `"Group Info"`, `"Shared Media"`).
    pub title: &'a str,
    /// Optional subtitle shown beneath the title (e.g. `"9 members"`).
    pub subtitle: Option<&'a str>,
    /// Show left back arrow button.
    pub show_back: bool,
    /// Show right close `X` button (typically when hosted in the third column).
    pub show_close: bool,
    /// Show inline search toggle button.
    pub show_search: bool,
    /// Show edit pencil button (`can_edit`).
    pub show_edit: bool,
    /// Overflow popup menu entries (if non-empty, shows the `⋮` button).
    pub menu_items: Vec<MenuItem>,
    /// The menu opens from "More" on the cover ([`InfoTopBar::open_menu`]): no `⋮` button.
    pub menu_on_cover: bool,
    /// Number of currently selected shared media items (`> 0` activates selection bar).
    pub selected_count: usize,
    /// The bar of the layer (`infoLayerTopBar`).
    pub layer: bool,
    /// The colour of the buttons over a coloured cover (`updateButtonsColorOverride`).
    pub ink: Option<Color32>,
    /// Draw only the buttons over the profile cover (no background, title or shadow), like
    /// tdesktop's transparent `TopBar` over `Info::Profile::TopBar`.
    pub overlay: bool,
}

/// Stateful controller for the Info section top bar (`Info::TopBar`).
#[derive(Debug, Default)]
pub struct InfoTopBar {
    search_open: bool,
    search_query: String,
    /// The field of the search.
    search_field: Option<egui::Id>,
    /// Escape was for the search on the last frame.
    search_has_keys: bool,
    menu_state: PopupMenuState,
}

impl InfoTopBar {
    /// Creates a new top bar with closed search and menu.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether the inline search bar is currently expanded.
    #[must_use]
    pub const fn is_search_open(&self) -> bool {
        self.search_open
    }

    /// Returns the active search query string (empty when search is closed).
    #[must_use]
    pub fn search_query(&self) -> &str {
        if self.search_open {
            &self.search_query
        } else {
            ""
        }
    }

    /// Opens the menu with its top-right corner at `anchor` (`TopBar::showTopBarMenu`).
    pub fn open_menu(
        &mut self,
        ctx: &egui::Context,
        anchor: Pos2,
        items: &[MenuItem],
        colors: &dyn Colors,
    ) {
        let popup_st = PopupMenuStyle::default_popup(colors);
        let left = anchor.x - menu_width(items, &popup_st);
        self.menu_state
            .open_at(ctx, Pos2::new(left, anchor.y), &popup_st);
    }

    /// Opens inline search mode.
    pub fn open_search(&mut self) {
        self.search_open = true;
    }

    /// Clears and closes inline search mode.
    pub fn close_search(&mut self) {
        self.search_open = false;
        self.search_query.clear();
    }

    /// Handles Escape priority (`TopBar::checkBeforeCloseByEscape`):
    /// clears search text first, then exits search mode; returns `true` if consumed.
    pub fn handle_escape(&mut self) -> bool {
        if !self.search_open {
            return false;
        }
        if !self.search_query.is_empty() {
            self.search_query.clear();
        } else {
            self.search_open = false;
        }
        true
    }

    /// Renders the `54px` top bar inside `ui` and returns any emitted [`TopBarAction`].
    pub fn show(
        &mut self,
        ui: &mut Ui,
        id_salt: &str,
        cfg: &TopBarConfig<'_>,
        colors: &dyn Colors,
    ) -> Option<TopBarAction> {
        let mut action = None;
        let width = ui.available_width().max(180.0);
        let (bar_rect, _) =
            ui.allocate_exact_size(Vec2::new(width, top_bar_height(cfg.layer)), Sense::hover());

        let center_y = bar_rect.center().y;
        let title_font = font_id_from_style(st::info_top_bar_title.style.font);
        let title_fg = resolve_color_ref(st::info_top_bar_title.text_fg, colors);

        if cfg.selected_count > 0 {
            // Media multi-selection bar (`Info::TopBar::selectionMode`).
            let cancel_rect = Rect::from_center_size(
                Pos2::new(bar_rect.min.x + 26.0, center_y),
                Vec2::splat(40.0),
            );
            if top_bar_icon_btn(
                ui,
                (id_salt, "sel_cancel"),
                cancel_rect,
                &st::info_top_bar_media_cancel.icon,
                &st::info_top_bar_media_cancel.icon_over,
                strings::TOOLTIP_CANCEL_SELECTION,
                cfg.ink,
                colors,
            ) {
                action = Some(TopBarAction::CancelSelection);
            }

            let count_text = if cfg.selected_count == 1 {
                strings::TOP_BAR_SELECTED_ONE.to_owned()
            } else {
                format!(
                    "{} {}",
                    cfg.selected_count,
                    strings::TOP_BAR_SELECTED_SUFFIX
                )
            };
            ui.painter().text(
                Pos2::new(bar_rect.min.x + 56.0, center_y),
                Align2::LEFT_CENTER,
                count_text,
                title_font,
                title_fg,
            );

            let del_rect = Rect::from_center_size(
                Pos2::new(bar_rect.max.x - 26.0, center_y),
                Vec2::splat(40.0),
            );
            if top_bar_icon_btn(
                ui,
                (id_salt, "sel_delete"),
                del_rect,
                &st::info_top_bar_delete.icon,
                &st::info_top_bar_delete.icon_over,
                &tr::lng_selected_delete(),
                cfg.ink,
                colors,
            ) {
                action = Some(TopBarAction::DeleteSelected);
            }

            let fwd_rect = Rect::from_center_size(
                Pos2::new(bar_rect.max.x - 70.0, center_y),
                Vec2::splat(40.0),
            );
            if top_bar_icon_btn(
                ui,
                (id_salt, "sel_forward"),
                fwd_rect,
                &st::info_top_bar_forward.icon,
                &st::info_top_bar_forward.icon_over,
                &tr::lng_selected_forward(),
                cfg.ink,
                colors,
            ) {
                action = Some(TopBarAction::ForwardSelected);
            }
        } else if self.search_open && cfg.show_search {
            // In the column at the side Escape is for the field with the keyboard, if that is another
            // one: an edit in the chat ends before this search.
            let field = self.search_field;
            let elsewhere = !tg_ui::over::is_covered(ui.ctx())
                && ui
                    .memory(|m| m.focused())
                    .is_some_and(|at| Some(at) != field);
            // Escape itself takes the keyboard from this field, and the one of the chat has it by now:
            // the press is for who had it on the last frame.
            let had_keys = std::mem::replace(&mut self.search_has_keys, !elsewhere);
            if (had_keys || !elsewhere)
                && tg_ui::over::Over::strip(ui.ctx(), ("tg_info_search", &id_salt)).back()
            {
                self.handle_escape();
            }

            let back_rect = Rect::from_center_size(
                Pos2::new(bar_rect.min.x + 26.0, center_y),
                Vec2::splat(40.0),
            );
            if top_bar_icon_btn(
                ui,
                (id_salt, "search_back"),
                back_rect,
                &st::info_top_bar_back_icon,
                &st::info_top_bar_back_icon_over,
                strings::TOOLTIP_EXIT_SEARCH,
                cfg.ink,
                colors,
            ) {
                self.close_search();
            }

            let clear_w = if self.search_query.is_empty() {
                12.0
            } else {
                44.0
            };
            let field_rect = Rect::from_min_max(
                Pos2::new(bar_rect.min.x + 52.0, bar_rect.min.y + 10.0),
                Pos2::new(
                    (bar_rect.max.x - clear_w).max(bar_rect.min.x + 110.0),
                    bar_rect.max.y - 10.0,
                ),
            );
            let mut f_ui = ui.new_child(egui::UiBuilder::new().max_rect(field_rect));
            let search_ph = tr::lng_dlg_filter();
            let field = InputField::single_line(
                &format!("{id_salt}_topbar_search"),
                &mut self.search_query,
                &search_ph,
                InputFieldStyle::rounded_search(colors),
            )
            .width(field_rect.width())
            .show(&mut f_ui);
            self.search_field = Some(field.id);

            if !self.search_query.is_empty() {
                let clr_rect = Rect::from_center_size(
                    Pos2::new(bar_rect.max.x - 24.0, center_y),
                    Vec2::splat(36.0),
                );
                if top_bar_icon_btn(
                    ui,
                    (id_salt, "search_clear"),
                    clr_rect,
                    &st::info_top_bar_close.icon,
                    &st::info_top_bar_close.icon_over,
                    strings::TOOLTIP_CLEAR_SEARCH,
                    cfg.ink,
                    colors,
                ) {
                    self.search_query.clear();
                }
            }
        } else {
            // Over the profile cover tdesktop uses the `infoTopBarBlack*` buttons
            // (`windowBoldFg` icons, `info_profile_top_bar.style`).
            let (back_icon, back_icon_over) = if cfg.overlay {
                (
                    st::info_top_bar_black_back.icon,
                    st::info_top_bar_black_back.icon_over,
                )
            } else {
                (st::info_top_bar_back_icon, st::info_top_bar_back_icon_over)
            };
            let bar = if cfg.layer {
                &st::info_layer_top_bar
            } else {
                &st::info_top_bar
            };
            let title_at = if cfg.subtitle.is_some() {
                bar.title_with_subtitle_position
            } else {
                bar.title_position
            };
            let mut left_x = bar_rect.min.x + title_at.x.0 as f32;
            if cfg.show_back {
                // `infoTopBarBack`: 60 px wide, the 32 px icon at x = 11.
                let back_rect = Rect::from_center_size(
                    Pos2::new(
                        bar_rect.min.x + if cfg.layer { 26.0 } else { 27.0 },
                        center_y,
                    ),
                    Vec2::splat(40.0),
                );
                if top_bar_icon_btn(
                    ui,
                    (id_salt, "back"),
                    back_rect,
                    &back_icon,
                    &back_icon_over,
                    &tr::lng_go_back(),
                    cfg.ink,
                    colors,
                ) {
                    action = Some(TopBarAction::Back);
                }
                left_x = bar_rect.min.x + bar.back.width.0 as f32;
            }

            // Right-side action buttons from right to left.
            let mut right_x = bar_rect.max.x - 6.0;
            if cfg.show_close {
                // `infoTopBarClose`: 48 px wide at the right edge, the 32 px icon at x = 5.
                let close_st = if cfg.overlay {
                    &st::info_top_bar_black_close
                } else {
                    &st::info_top_bar_close
                };
                let r = Rect::from_center_size(
                    Pos2::new(
                        bar_rect.max.x - if cfg.layer { 28.0 } else { 27.0 },
                        center_y,
                    ),
                    Vec2::splat(40.0),
                );
                if top_bar_icon_btn(
                    ui,
                    (id_salt, "close"),
                    r,
                    &close_st.icon,
                    &close_st.icon_over,
                    &tr::lng_close(),
                    cfg.ink,
                    colors,
                ) {
                    action = Some(TopBarAction::Close);
                }
                right_x -= 40.0;
            }

            if !cfg.menu_items.is_empty() && !cfg.menu_on_cover {
                let r =
                    Rect::from_center_size(Pos2::new(right_x - 20.0, center_y), Vec2::splat(40.0));
                let menu_st = if cfg.overlay {
                    &st::info_top_bar_black_menu
                } else {
                    &st::info_top_bar_menu
                };
                if top_bar_icon_btn(
                    ui,
                    (id_salt, "menu"),
                    r,
                    &menu_st.icon,
                    &menu_st.icon_over,
                    strings::TOOLTIP_MORE_ACTIONS,
                    cfg.ink,
                    colors,
                ) {
                    let popup_st = PopupMenuStyle::default_popup(colors);
                    self.menu_state.open_at(
                        ui.ctx(),
                        Pos2::new(r.min.x - 120.0, r.max.y + 2.0),
                        &popup_st,
                    );
                }
                right_x -= 40.0;
            }

            if cfg.show_edit {
                let r =
                    Rect::from_center_size(Pos2::new(right_x - 20.0, center_y), Vec2::splat(40.0));
                if top_bar_icon_btn(
                    ui,
                    (id_salt, "edit"),
                    r,
                    &st::info_top_bar_edit.icon,
                    &st::info_top_bar_edit.icon_over,
                    strings::TOOLTIP_EDIT,
                    cfg.ink,
                    colors,
                ) {
                    action = Some(TopBarAction::Edit);
                }
                right_x -= 40.0;
            }

            if cfg.show_search {
                let r =
                    Rect::from_center_size(Pos2::new(right_x - 20.0, center_y), Vec2::splat(40.0));
                if top_bar_icon_btn(
                    ui,
                    (id_salt, "search"),
                    r,
                    &st::info_top_bar_search.icon,
                    &st::info_top_bar_search.icon_over,
                    strings::TOOLTIP_SEARCH,
                    cfg.ink,
                    colors,
                ) {
                    self.search_open = true;
                }
            }

            // Title (+ optional subtitle) clipped safely to available center width.
            let title_text = if cfg.overlay { "" } else { cfg.title };
            let title_clip = Rect::from_min_max(
                Pos2::new(left_x, bar_rect.min.y),
                Pos2::new(right_x.max(left_x + 40.0), bar_rect.max.y),
            );
            let p = ui.painter().with_clip_rect(title_clip);
            if let Some(sub) = cfg.subtitle.filter(|_| !cfg.overlay) {
                p.text(
                    Pos2::new(left_x, bar_rect.min.y + title_at.y.0 as f32),
                    Align2::LEFT_TOP,
                    cfg.title,
                    font_id_from_style(bar.title_with_subtitle.style.font),
                    title_fg,
                );
                p.text(
                    Pos2::new(left_x, bar_rect.min.y + bar.subtitle_position.y.0 as f32),
                    Align2::LEFT_TOP,
                    sub,
                    font_id_from_style(bar.subtitle.style.font),
                    colors.color("windowSubTextFg"),
                );
            } else {
                p.text(
                    Pos2::new(left_x, bar_rect.min.y + title_at.y.0 as f32),
                    Align2::LEFT_TOP,
                    title_text,
                    font_id_from_style(bar.title.style.font),
                    resolve_color_ref(bar.title.text_fg, colors),
                );
            }
        }

        // Bottom 1px hairline shadow (`shadowFg`).
        if !cfg.overlay {
            ui.painter().line_segment(
                [
                    Pos2::new(bar_rect.left(), bar_rect.bottom()),
                    Pos2::new(bar_rect.right(), bar_rect.bottom()),
                ],
                Stroke::new(1.0, colors.color("shadowFg")),
            );
        }

        // Render floating popup menu when open.
        if !cfg.menu_items.is_empty() {
            let popup_st = PopupMenuStyle::default_popup(colors);
            let toggle_st = ToggleStyle::default_toggle(colors);
            if let Some(cmd) = self.menu_state.show(
                ui.ctx(),
                Id::unique((id_salt, "info_topbar_popup")),
                &cfg.menu_items,
                &popup_st,
                &toggle_st,
            ) {
                action = Some(TopBarAction::MenuCommand(cmd));
            }
        }

        action
    }
}

/// The width [`PopupMenuState::show`] gives a menu with icons.
fn menu_width(items: &[MenuItem], style: &PopupMenuStyle) -> f32 {
    let menu = &style.menu;
    let icons = st::menu_with_icons.item_padding.left.0 as f32;
    let rows = items.iter().map(|item| match item {
        MenuItem::Action { label, .. } => label.chars().count() as f32 * 7.2,
        MenuItem::Toggle { label, .. } => label.chars().count() as f32 * 7.2 + 48.0,
        MenuItem::Separator => 0.0,
    });
    let widest = rows.fold(0.0, f32::max);
    (menu.item_padding.left.max(icons) + widest + menu.item_padding.right)
        .clamp(menu.width_min, menu.width_max)
}

/// Paints a circular hoverable top-bar icon button backed by real `tg_style` icons.
#[allow(clippy::too_many_arguments)]
fn top_bar_icon_btn(
    ui: &mut Ui,
    id_salt: (&str, &str),
    rect: Rect,
    icon: &Icon,
    icon_over: &Icon,
    tooltip: &str,
    ink: Option<Color32>,
    colors: &dyn Colors,
) -> bool {
    let resp = ui.interact(rect, ui.make_persistent_id(id_salt), Sense::click());
    if !tooltip.is_empty() {
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, tooltip)
        });
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter().circle_filled(
            rect.center(),
            (rect.width().min(rect.height()) * 0.45).min(18.0),
            colors.color("windowBgOver"),
        );
    }
    let active_icon = if resp.hovered() && !icon_over.is_empty() {
        icon_over
    } else {
        icon
    };
    // tdesktop draws `IconButton` icons at their natural size (32 px boxes for `info/*`).
    paint_style_icon(
        ui.painter(),
        rect,
        *active_icon,
        &ColorsResolver(colors),
        ink,
    );
    let resp = if !tooltip.is_empty() {
        resp.on_hover_text(tooltip)
    } else {
        resp
    };
    resp.clicked()
}
