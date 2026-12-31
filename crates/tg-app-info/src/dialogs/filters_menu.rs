//! Vertical chat folders sidebar and horizontal folder tabs strip.
//!
//! Port origin: `Telegram/SourceFiles/window/window_filters_menu.h`,
//! `Telegram/SourceFiles/window/window_filters_menu.cpp`,
//! `Telegram/SourceFiles/dialogs/dialogs_widget.cpp` (`toggleFiltersMenu`),
//! and `Telegram/SourceFiles/ui/controls/filter_link_header.cpp`.

use std::sync::Arc;

use egui::text::LayoutJob;
use egui::{
    Color32, CornerRadius, CursorIcon, Galley, Id, Painter, Pos2, Rect, ScrollArea, Sense, Ui, Vec2,
};
use tg_ui::effects::ripple::{RippleMask, update_and_paint_ripple};
use tg_ui::fonts::{ensure_tdesktop_fonts, font_id_from_style};
use tg_ui::icons::paint_style_icon;
use tg_ui::stand_in::{PopupMenuStyle, ToggleStyle};
use tg_ui::style::RippleAnimationStyle;
use tg_ui::tg_style::st;
use tg_ui::theme::Colors;
use tg_ui::widgets::menu::{MenuItem, PopupMenuState};

use crate::dialogs::backend::{ChatFolder, FolderIconKind};
use crate::dialogs::entry_menu::CURSOR_SHIFT;
use crate::dialogs::layout::{DialogColors, icon_size, paint_icon_at, paint_text_from_top};
use crate::dialogs::slider_tabs::{SLIDER_TABS_HEIGHT, SliderTab, show_slider_tabs};
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::FilterId;

/// Width of the vertical folders sidebar (`st::windowFiltersWidth = 72px`).
pub const FILTERS_SIDEBAR_WIDTH: f32 = st::window_filters_width.0 as f32;

/// Height of the top main-menu button in the vertical sidebar (`54px`).
pub const SIDEBAR_MENU_BUTTON_HEIGHT: f32 = 54.0;

/// Height of a single folder button in the vertical sidebar (`st::windowFiltersButton = 62px`).
pub const SIDEBAR_FOLDER_BUTTON_HEIGHT: f32 = st::window_filters_button.min_height.0 as f32;

/// Height of the horizontal folder tabs strip (`st::dialogsSearchTabs`).
pub const HORIZONTAL_TABS_HEIGHT: f32 = SLIDER_TABS_HEIGHT;

/// Events emitted by [`FiltersMenuWidget`] (vertical sidebar) or [`show_horizontal_folder_tabs`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FiltersMenuAction {
    /// Hamburger menu button clicked.
    OpenMainMenu,
    /// User selected a chat folder.
    SelectFolder(FilterId),
    /// User clicked the bottom "Edit" button or "Edit Folders" context item.
    OpenFoldersSettings,
    /// User requested editing a specific folder from its context menu.
    EditFolder(FilterId),
    /// User chose "Mark All as Read" on a folder.
    MarkFolderRead(FilterId),
    /// User dragged folders to a new order.
    ReorderFolders(Vec<FilterId>),
}

/// Stateful vertical folders sidebar (`Window::FiltersMenu`).
#[derive(Debug, Default)]
pub struct FiltersMenuWidget {
    context_menu: PopupMenuState,
    context_folder: Option<FilterId>,
    dragging_folder: Option<FilterId>,
    drag_start_y: f32,
    include_muted_in_badges: bool,
}

impl FiltersMenuWidget {
    /// Creates a new vertical filters sidebar widget.
    #[must_use]
    pub fn new() -> Self {
        Self {
            context_menu: PopupMenuState::new(),
            context_folder: None,
            dragging_folder: None,
            drag_start_y: 0.0,
            include_muted_in_badges: true,
        }
    }

    /// Configures whether muted unread chats contribute to folder badge counts.
    pub fn set_include_muted_in_badges(&mut self, include: bool) {
        self.include_muted_in_badges = include;
    }

    /// Whether muted unread chats contribute to folder badge counts.
    #[must_use]
    pub const fn includes_muted_in_badges(&self) -> bool {
        self.include_muted_in_badges
    }

    /// Renders the vertical folders sidebar inside `ui` (`72px` wide).
    pub fn show(
        &mut self,
        ui: &mut Ui,
        folders: &[ChatFolder],
        active_filter: FilterId,
        palette: &Palette,
    ) -> Option<FiltersMenuAction> {
        ensure_tdesktop_fonts(ui.ctx());
        let colors = DialogColors::new(palette);
        let sidebar_bg = colors.color("sideBarBg");
        let sidebar_bg_active = colors.color("sideBarBgActive");
        let sidebar_fg = colors.color("sideBarTextFg");
        let sidebar_fg_active = colors.color("sideBarTextFgActive");

        let mut action = None;
        let rect = ui.max_rect();
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, sidebar_bg);
        ui.spacing_mut().item_spacing = Vec2::ZERO;

        // 1. Top hamburger button (`_menu` in `window_filters_menu.cpp`).
        let (menu_rect, menu_resp) = ui.allocate_exact_size(
            Vec2::new(rect.width(), SIDEBAR_MENU_BUTTON_HEIGHT),
            Sense::click(),
        );
        menu_resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, tg_lang::tr::lng_main_menu())
        });
        if menu_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        paint_side_bar_ripple(ui.painter(), &menu_resp, &colors);
        let menu_icon = st::window_filters_main_menu.icon;
        paint_icon_at(
            ui.painter(),
            menu_rect.min + ((menu_rect.size() - icon_size(menu_icon)) / 2.0).floor(),
            menu_icon,
            &colors,
        );
        if menu_resp.clicked() {
            action = Some(FiltersMenuAction::OpenMainMenu);
        }

        // 2. Scrollable folder buttons + bottom "Edit" button.
        let mut reorder_request: Option<(usize, usize)> = None;
        ScrollArea::vertical()
            .id_salt("tg_filters_sidebar_scroll")
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;

                for (idx, folder) in folders.iter().enumerate() {
                    let selected = folder.id == active_filter;
                    // The id-0 folder is always `lng_filters_all` (`FiltersMenu::prepareButton`).
                    let display_title = sidebar_folder_title(folder);
                    let title = SideBarLabel::new(ui.painter(), &display_title, rect.width());
                    let (btn_rect, resp) = ui.allocate_exact_size(
                        Vec2::new(rect.width(), title.button_height()),
                        Sense::click_and_drag(),
                    );
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let is_dragging_this = self.dragging_folder == Some(folder.id);
                    let row_bg = if selected || is_dragging_this {
                        sidebar_bg_active
                    } else {
                        sidebar_bg
                    };
                    ui.painter()
                        .rect_filled(btn_rect, CornerRadius::ZERO, row_bg);
                    paint_side_bar_ripple(ui.painter(), &resp, &colors);
                    let fg = if selected {
                        sidebar_fg_active
                    } else {
                        sidebar_fg
                    };

                    let icon = folder_style_icon(folder.icon, selected);
                    paint_icon_at(
                        ui.painter(),
                        side_bar_icon_pos(btn_rect, icon),
                        icon,
                        &colors,
                    );
                    title.paint(ui.painter(), btn_rect, fg);

                    // Unread badge (`window_filters_menu.cpp:603-613`).
                    let (badge_count, badge_muted) =
                        folder.unread.badge_display(self.include_muted_in_badges);
                    let folder_label = if badge_count > 0 {
                        format!("{display_title} ({badge_count} unread)")
                    } else {
                        display_title.clone()
                    };
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::Button,
                            true,
                            selected,
                            folder_label.clone(),
                        )
                    });
                    if badge_count > 0 {
                        let text = format_sidebar_badge(badge_count);
                        paint_side_bar_badge(
                            ui.painter(),
                            btn_rect,
                            text,
                            colors.color(match (selected, badge_muted) {
                                (true, true) => "sideBarBadgeBgMutedActive",
                                (true, false) => "sideBarBadgeBgActive",
                                (false, true) => "sideBarBadgeBgMuted",
                                (false, false) => "sideBarBadgeBg",
                            }),
                            colors.color("sideBarBadgeFg"),
                            row_bg,
                        );
                    }

                    // Drag-and-drop reorder of custom folders (`idx > 0`, All Chats stays pinned at 0).
                    if idx > 0 && resp.drag_started() {
                        self.dragging_folder = Some(folder.id);
                        self.drag_start_y = resp
                            .interact_pointer_pos()
                            .map_or(btn_rect.center().y, |p| p.y);
                    }
                    if is_dragging_this {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let delta = pos.y - self.drag_start_y;
                            if delta.abs() > SIDEBAR_FOLDER_BUTTON_HEIGHT * 0.65 {
                                let target = if delta > 0.0 {
                                    (idx + 1).min(folders.len().saturating_sub(1))
                                } else {
                                    idx.saturating_sub(1).max(1)
                                };
                                if target != idx {
                                    reorder_request = Some((idx, target));
                                    self.drag_start_y = pos.y;
                                }
                            }
                        }
                        if resp.drag_stopped() {
                            self.dragging_folder = None;
                        }
                    }

                    if resp.clicked() && !is_dragging_this {
                        action = Some(FiltersMenuAction::SelectFolder(folder.id));
                    }
                    if resp.secondary_clicked() {
                        let anchor = resp
                            .interact_pointer_pos()
                            .unwrap_or(btn_rect.right_center());
                        let menu_style = PopupMenuStyle::default_popup(&colors);
                        self.context_folder = Some(folder.id);
                        self.context_menu
                            .open_at(ui.ctx(), anchor + CURSOR_SHIFT, &menu_style);
                    }
                }

                // Bottom "Edit" button (`_setup` in `window_filters_menu.cpp:438-442`).
                let edit_title = tg_lang::tr::lng_filters_setup();
                let edit_title = SideBarLabel::new(ui.painter(), &edit_title, rect.width());
                let (edit_rect, edit_resp) = ui.allocate_exact_size(
                    Vec2::new(rect.width(), edit_title.button_height()),
                    Sense::click(),
                );
                edit_resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        true,
                        tg_lang::tr::lng_filters_setup(),
                    )
                });
                if edit_resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                paint_side_bar_ripple(ui.painter(), &edit_resp, &colors);
                paint_icon_at(
                    ui.painter(),
                    side_bar_icon_pos(edit_rect, st::filters_edit),
                    st::filters_edit,
                    &colors,
                );
                edit_title.paint(ui.painter(), edit_rect, sidebar_fg);
                if edit_resp.clicked() {
                    action = Some(FiltersMenuAction::OpenFoldersSettings);
                }
            });

        if let Some((from, to)) = reorder_request {
            let mut order: Vec<FilterId> = folders.iter().map(|f| f.id).collect();
            let item = order.remove(from);
            order.insert(to, item);
            action = Some(FiltersMenuAction::ReorderFolders(order));
        }

        // 3. Folder right-click context menu (`FiltersMenu::showMenu`).
        if let Some(folder_id) = self.context_folder {
            let menu_style = PopupMenuStyle::default_popup(&colors);
            let toggle_style = ToggleStyle::default_toggle(&colors);
            let mut items = vec![
                if folder_id == FilterId::ALL {
                    MenuItem::action("edit_all", tg_lang::tr::lng_filters_setup_menu())
                } else {
                    MenuItem::action("edit_folder", tg_lang::tr::lng_filters_context_edit())
                }
                .with_style_icon(st::menu_icon_edit),
            ];
            // `MarkAsReadMenu` is offered while there is something to read.
            if folders
                .iter()
                .any(|folder| folder.id == folder_id && folder.unread.badge_display(true).0 > 0)
            {
                items.push(
                    MenuItem::action("mark_read", tg_lang::tr::lng_context_mark_read_all())
                        .with_style_icon(st::menu_icon_mark_read),
                );
            }
            if let Some(triggered) = self.context_menu.show(
                ui.ctx(),
                Id::unique("tg_filters_sidebar_ctx"),
                &items,
                &menu_style,
                &toggle_style,
            ) {
                match triggered.as_str() {
                    "edit_all" => action = Some(FiltersMenuAction::OpenFoldersSettings),
                    "edit_folder" => action = Some(FiltersMenuAction::EditFolder(folder_id)),
                    "mark_read" => action = Some(FiltersMenuAction::MarkFolderRead(folder_id)),
                    _ => {}
                }
            }
            if !self.context_menu.is_open() {
                self.context_folder = None;
            }
        }

        action
    }
}

/// Renders the horizontal folder tabs strip shown inside the dialogs column when the vertical
/// sidebar is disabled or narrow (`AddChatFiltersTabsStrip` in `dialogs_widget.cpp`).
pub fn show_horizontal_folder_tabs(
    ui: &mut Ui,
    folders: &[ChatFolder],
    active_filter: FilterId,
    palette: &Palette,
) -> Option<FilterId> {
    show_folder_tabs_counting(ui, folders, active_filter, true, palette)
}

/// [`show_horizontal_folder_tabs`] with muted chats in the numbers or not
/// (`Data::IncludeMutedCounterFoldersValue`).
pub(crate) fn show_folder_tabs_counting(
    ui: &mut Ui,
    folders: &[ChatFolder],
    active_filter: FilterId,
    include_muted: bool,
    palette: &Palette,
) -> Option<FilterId> {
    ensure_tdesktop_fonts(ui.ctx());
    let colors = DialogColors::new(palette);
    let bar_rect = ui
        .allocate_space(Vec2::new(ui.available_width(), HORIZONTAL_TABS_HEIGHT))
        .1;
    let tabs: Vec<SliderTab> = folders
        .iter()
        .map(|folder| {
            let label = tabs_folder_title(folder);
            let (count, muted) = folder.unread.badge_display(include_muted);
            SliderTab {
                spoken: if count > 0 {
                    format!("{label} ({count} unread)")
                } else {
                    label.clone()
                },
                label,
                badge: (count > 0).then(|| (format_sidebar_badge(count), muted)),
                active: folder.id == active_filter,
            }
        })
        .collect();
    let clicked = show_slider_tabs(
        ui,
        "tg_horizontal_folder_tabs",
        bar_rect,
        egui::Role::Button,
        &tabs,
        &colors,
    )?;
    folders.get(clicked).map(|folder| folder.id)
}

/// Title shown for `folder` in the vertical sidebar (`lng_filters_all` for the id-0 folder).
#[must_use]
pub fn sidebar_folder_title(folder: &ChatFolder) -> String {
    if folder.id == FilterId::ALL {
        tg_lang::tr::lng_filters_all()
    } else {
        folder.title.clone()
    }
}

/// Title shown for `folder` in the horizontal tabs (`lng_filters_all_short` for the id-0 folder).
#[must_use]
pub fn tabs_folder_title(folder: &ChatFolder) -> String {
    if folder.id == FilterId::ALL {
        tg_lang::tr::lng_filters_all_short()
    } else {
        folder.title.clone()
    }
}

/// Formats folder sidebar badge count (`> 999 -> "99+"`, matching `window_filters_menu.cpp:608-612`).
#[must_use]
pub fn format_sidebar_badge(count: u32) -> String {
    if count == 0 {
        String::new()
    } else if count > 999 {
        "99+".to_owned()
    } else {
        count.to_string()
    }
}

/// The label of a button in the folder column, on up to three lines (`Ui::SideBarButton`).
struct SideBarLabel {
    galley: Arc<Galley>,
}

impl SideBarLabel {
    fn new(painter: &Painter, title: &str, button_width: f32) -> Self {
        let style = &st::window_filters_button;
        let mut job = LayoutJob::simple(
            title.to_owned(),
            font_id_from_style(style.style.font),
            Color32::PLACEHOLDER,
            button_width - 2.0 * style.text_skip.0 as f32,
        );
        job.halign = egui::Align::Center;
        // `kMaxLabelLines`.
        job.wrap.max_rows = 3;
        Self {
            galley: painter.layout_job(job),
        }
    }

    /// `SideBarButton::resizeGetHeight`.
    fn button_height(&self) -> f32 {
        let rows = self.galley.rows.len().max(1) as f32;
        let add = self.galley.size().y * (rows - 1.0) / rows;
        SIDEBAR_FOLDER_BUTTON_HEIGHT + add.round()
    }

    fn paint(&self, painter: &Painter, button: Rect, fg: Color32) {
        let top = button.top() + st::window_filters_button.text_top.0 as f32;
        let at = Pos2::new(button.center().x, top);
        painter.galley(at, Arc::clone(&self.galley), fg);
    }
}

/// The ripple of a pressed button in the folder column; the pointer alone changes nothing.
fn paint_side_bar_ripple(painter: &Painter, resp: &egui::Response, colors: &DialogColors<'_>) {
    update_and_paint_ripple(
        painter,
        resp.id,
        resp.rect,
        RippleMask::Rect,
        &RippleAnimationStyle::from_tg(&st::window_filters_button.ripple, colors),
        resp.is_pointer_button_down_on(),
        None,
    );
}

/// `SideBarButton::iconLeft`, `iconTop`.
fn side_bar_icon_pos(button: Rect, icon: tg_ui::tg_style::Icon) -> Pos2 {
    let position = st::window_filters_button.icon_position;
    let free = ((button.size() - icon_size(icon)) / 2.0).floor();
    let at = |position: i32, free: f32| {
        if position < 0 { free } else { position as f32 }
    };
    button.min + Vec2::new(at(position.x.0, free.x), at(position.y.0, free.y))
}

/// The counter over the icon of a folder, with a gap of `bg` around (`SideBarButton::paintEvent`,
/// `validateIconCache`).
fn paint_side_bar_badge(
    painter: &Painter,
    button: Rect,
    text: String,
    badge_bg: Color32,
    fg: Color32,
    bg: Color32,
) {
    let style = &st::window_filters_button;
    let galley = painter.layout_no_wrap(text, font_id_from_style(style.badge_style.font), fg);
    let height = style.badge_height.0 as f32;
    let text_w = galley.size().x.ceil();
    let width = (text_w + 2.0 * style.badge_skip.0 as f32).max(height);
    let left = ((button.width() / 2.0).floor() + style.badge_position.x.0 as f32)
        .min(button.width() - width - st::default_scroll_area.width.0 as f32);
    let badge = Rect::from_min_size(
        button.min + Vec2::new(left, style.badge_position.y.0 as f32),
        Vec2::new(width, height),
    );
    let stroke = style.badge_stroke.0 as f32;
    let radius = height / 2.0;
    painter.rect_filled(badge.expand(stroke), radius + stroke, bg);
    painter.rect_filled(badge, radius, badge_bg);
    let font_height = galley.size().y.round();
    paint_text_from_top(
        painter,
        Pos2::new(
            badge.left() + ((width - text_w) / 2.0).floor(),
            badge.top() + ((height - font_height) / 2.0).floor(),
        ),
        galley,
        style.badge_style.font.scaled_size() as f32,
        fg,
    );
}

fn folder_style_icon(icon: FolderIconKind, active: bool) -> tg_ui::tg_style::Icon {
    match (icon, active) {
        (FolderIconKind::All, false) => st::folders_all,
        (FolderIconKind::All, true) => st::folders_all_active,
        (FolderIconKind::Unread, false) => st::folders_unread,
        (FolderIconKind::Unread, true) => st::folders_unread_active,
        (FolderIconKind::Unmuted, false) => st::folders_unmuted,
        (FolderIconKind::Unmuted, true) => st::folders_unmuted_active,
        (FolderIconKind::Private, false) => st::folders_private,
        (FolderIconKind::Private, true) => st::folders_private_active,
        (FolderIconKind::Groups, false) => st::folders_groups,
        (FolderIconKind::Groups, true) => st::folders_groups_active,
        (FolderIconKind::Channels, false) => st::folders_channels,
        (FolderIconKind::Channels, true) => st::folders_channels_active,
        (FolderIconKind::Bots, false) => st::folders_bots,
        (FolderIconKind::Bots, true) => st::folders_bots_active,
        (FolderIconKind::Work, false) => st::folders_work,
        (FolderIconKind::Work, true) => st::folders_work_active,
        (FolderIconKind::Star, false) => st::folders_favorite,
        (FolderIconKind::Star, true) => st::folders_favorite_active,
        (FolderIconKind::Book, false) => st::folders_book,
        (FolderIconKind::Book, true) => st::folders_book_active,
        (FolderIconKind::Game, false) => st::folders_game,
        (FolderIconKind::Game, true) => st::folders_game_active,
        (FolderIconKind::Cat, false) => st::folders_cat,
        (FolderIconKind::Cat, true) => st::folders_cat_active,
        (FolderIconKind::Money, false) => st::folders_money,
        (FolderIconKind::Money, true) => st::folders_money_active,
        (FolderIconKind::Light, false) => st::folders_light,
        (FolderIconKind::Light, true) => st::folders_light_active,
        (FolderIconKind::Like, false) => st::folders_like,
        (FolderIconKind::Like, true) => st::folders_like_active,
        (FolderIconKind::Note, false) => st::folders_note,
        (FolderIconKind::Note, true) => st::folders_note_active,
        (FolderIconKind::Palette, false) => st::folders_palette,
        (FolderIconKind::Palette, true) => st::folders_palette_active,
        (FolderIconKind::Travel, false) => st::folders_travel,
        (FolderIconKind::Travel, true) => st::folders_travel_active,
        (FolderIconKind::Sport, false) => st::folders_sport,
        (FolderIconKind::Sport, true) => st::folders_sport_active,
        (FolderIconKind::Study, false) => st::folders_study,
        (FolderIconKind::Study, true) => st::folders_study_active,
        (FolderIconKind::Airplane, false) => st::folders_airplane,
        (FolderIconKind::Airplane, true) => st::folders_airplane_active,
        (FolderIconKind::Crown, false) => st::folders_crown,
        (FolderIconKind::Crown, true) => st::folders_crown_active,
        (FolderIconKind::Flower, false) => st::folders_flower,
        (FolderIconKind::Flower, true) => st::folders_flower_active,
        (FolderIconKind::Home, false) => st::folders_home,
        (FolderIconKind::Home, true) => st::folders_home_active,
        (FolderIconKind::Love, false) => st::folders_love,
        (FolderIconKind::Love, true) => st::folders_love_active,
        (FolderIconKind::Mask, false) => st::folders_mask,
        (FolderIconKind::Mask, true) => st::folders_mask_active,
        (FolderIconKind::Party, false) => st::folders_party,
        (FolderIconKind::Party, true) => st::folders_party_active,
        (FolderIconKind::Trade, false) => st::folders_trade,
        (FolderIconKind::Trade, true) => st::folders_trade_active,
        (FolderIconKind::Setup, false) => st::folders_setup,
        (FolderIconKind::Setup, true) => st::folders_setup_active,
        (FolderIconKind::Custom, false) => st::folders_custom,
        (FolderIconKind::Custom, true) => st::folders_custom_active,
    }
}

/// Paints a real tdesktop folder icon matching `ui/filter_icons.cpp` via `tg-ui`'s icon cache.
pub fn paint_folder_icon(painter: &Painter, rect: Rect, icon: FolderIconKind, fg: Color32) {
    let style_icon = folder_style_icon(icon, false);
    paint_style_icon(
        painter,
        rect,
        style_icon,
        &tg_ui::tg_style::DefaultPaletteResolver,
        Some(fg),
    );
}
