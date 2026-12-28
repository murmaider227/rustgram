//! Chat Folders (dialog filters) settings section, `EditFilterBox`, `FilterIconPanel`,
//! folder color tags toggle, and shareable multi-link invite manager integration.
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_folders.cpp`,
//! `Telegram/SourceFiles/boxes/filters/edit_filter_box.cpp`,
//! `Telegram/SourceFiles/ui/filter_icon_panel.cpp`,
//! and `Telegram/SourceFiles/boxes/filters/edit_filter_links.cpp`.

use egui::{Align2, Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use tg_app_core::user_error;
use tg_core::CoreSettings;
use tg_core::settings::ChatsFiltersTabsMode;
use tg_lang::tr;
use tg_ui::fonts::font_id_from_style;
use tg_ui::stand_in::{Colors, InputFieldStyle, RoundButtonStyle};
use tg_ui::tg_style::{Icon, st};
use tg_ui::widgets::buttons::RoundButton;
use tg_ui::widgets::input_field::InputField;

use super::folder_links::{
    FolderLinksAction, FolderLinksBoxState, FolderLinksView, LinksAsk, folder_tag_color32,
    paint_folder_color_swatch,
};

use super::backend::{
    ChatFolder, FOLDER_TAG_COLORS, FolderIcon, FolderInviteLink, MAX_FOLDER_TITLE_LEN,
    SettingsBackend, SettingsQueue, SettingsRead,
};
use super::strings;
use super::widgets::{
    paint_tinted_icon, settings_card, settings_checkbox_row, settings_divider, settings_radio_row,
    settings_row_pad_x, settings_toggle_row, subsection_title,
};
use super::work::{self, CARD, Page, PageWork, Task};

/// Number of icons per row in `Ui::FilterIconPanel` (`kIconsPerRow = 6`).
pub const FILTER_ICON_PANEL_COLUMNS: usize = 6;

/// Persistent UI state for the Chat Folders section.
#[derive(Debug, Clone, Default)]
pub struct FoldersState {
    /// Draft folder currently being created or edited (`EditFilterBox`).
    pub editing: Option<ChatFolder>,
    /// Validation error shown in `EditFilterBox`.
    pub editor_error: Option<String>,
    /// Whether the custom folder icon picker panel (`Ui::FilterIconPanel`) is open.
    pub icon_panel_open: bool,
    /// Active multi-link invite manager dialog (`EditFilterLinksBox`).
    pub links_box: Option<FolderLinksBoxState>,
    /// Last deleted folder held for quick Undo restoration.
    pub last_deleted: Option<ChatFolder>,
    /// Most recently exported shareable folder link `(folder_id, url)`.
    pub last_exported_link: Option<(i32, String)>,
    /// A link that came: it is copied while the page is still there.
    pub(super) to_copy: Option<String>,
    work: PageWork<Self>,
}

const RESTORE: Task = ("restore", 0);
const TAGS: Task = ("tags", 0);
/// The form of a link: a new one or a changed one.
const LINK: Task = ("link", 0);
/// Checking a shared folder for new chats, and adding them.
const NEW_CHATS: Task = ("new chats", 0);
const LINKS: Task = ("links", 0);

const fn deleting(folder: i32) -> Task {
    ("delete", folder as i64)
}

impl Page for FoldersState {
    fn work(&mut self) -> &mut PageWork<Self> {
        &mut self.work
    }

    fn show_error(&mut self, task: Task, text: String) {
        if task == CARD {
            self.editor_error = Some(text);
        } else if let Some(links) = self.links_box.as_mut() {
            links.error = Some(text);
        }
    }
}

impl FoldersState {
    pub(super) fn close_editor(&mut self) {
        self.work.forget(CARD);
        self.editing = None;
        self.editor_error = None;
        self.icon_panel_open = false;
    }

    fn edit(&mut self, folder: ChatFolder) {
        self.close_editor();
        self.editing = Some(folder);
    }

    /// The links of `folder`, asked for anew.
    fn open_links(&mut self, folder: ChatFolder) {
        self.close_links();
        self.links_box = Some(FolderLinksBoxState::new(
            folder.id,
            folder.title,
            folder.shareable,
            folder.included_peers,
        ));
    }

    pub(super) fn close_links(&mut self) {
        for task in [LINK, NEW_CHATS, LINKS] {
            self.work.forget(task);
        }
        self.links_box = None;
    }

    /// The open links, when they are of the folder that was asked about.
    fn links_of(&mut self, folder: i32) -> Option<&mut FolderLinksBoxState> {
        self.links_box.as_mut().filter(|b| b.filter_id == folder)
    }

    fn save(&mut self, backend: &mut dyn SettingsBackend, folder: ChatFolder) {
        self.editor_error = None;
        work::save(
            self,
            backend,
            SettingsQueue::Folders,
            CARD,
            move |backend| backend.save_folder(folder),
            |page, saved, is_open| {
                if is_open {
                    page.close_editor();
                }
                Some(format!("{}: '{}'", tr::lng_settings_save(), saved.title))
            },
        );
    }

    fn restore(&mut self, backend: &mut dyn SettingsBackend, deleted: ChatFolder) {
        let restored = ChatFolder { id: 0, ..deleted };
        work::ask(
            self,
            backend,
            SettingsQueue::Folders,
            RESTORE,
            move |backend| backend.save_folder(restored),
            |page, answer, _| match answer {
                Ok(_) => {
                    page.last_deleted = None;
                    Some(strings::FOLDERS_RESTORED_TOAST.to_owned())
                }
                Err(raw) => Some(user_error::toast_error("folders", &raw)),
            },
        );
    }

    pub(super) fn delete(&mut self, backend: &mut dyn SettingsBackend, folder: ChatFolder) {
        let id = folder.id;
        work::ask(
            self,
            backend,
            SettingsQueue::Folders,
            deleting(id),
            move |backend| backend.delete_folder(id),
            move |page, answer, _| {
                if let Err(raw) = answer {
                    return Some(user_error::toast_error("folders", &raw));
                }
                if page.editing.as_ref().is_some_and(|open| open.id == id) {
                    page.close_editor();
                }
                let note = format!("{}: '{}'", tr::lng_filters_remove_yes(), folder.title);
                page.last_deleted = Some(folder);
                Some(note)
            },
        );
    }

    /// Adds the suggested folder with this name: the list may be another one by then.
    fn accept(&mut self, backend: &mut dyn SettingsBackend, index: usize, title: String) {
        work::ask(
            self,
            backend,
            SettingsQueue::Folders,
            ("suggested", index as i64),
            move |backend| {
                let suggested = backend.suggested_folders();
                let place = suggested.iter().position(|s| s.folder.title == title);
                backend.accept_suggested_folder(place.unwrap_or(usize::MAX))
            },
            |_, answer, _| {
                Some(match answer {
                    Ok(added) => {
                        format!("{}: '{}'", tr::lng_filters_recommended_add(), added.title)
                    }
                    Err(raw) => user_error::toast_error("folders", &raw),
                })
            },
        );
    }

    fn show_tags(&mut self, backend: &mut dyn SettingsBackend, enabled: bool) {
        work::ask(
            self,
            backend,
            SettingsQueue::Folders,
            TAGS,
            move |backend| backend.set_folder_tags_enabled(enabled),
            move |_, answer, _| match answer {
                Ok(_) if enabled => Some("Folder tags enabled".to_owned()),
                Ok(_) => Some("Folder tags disabled".to_owned()),
                Err(raw) => user_error::toggle_folder_tags(&raw).into_text(),
            },
        );
    }

    fn export_link(&mut self, backend: &mut dyn SettingsBackend, folder: ChatFolder) {
        let id = folder.id;
        work::ask(
            self,
            backend,
            SettingsQueue::Folders,
            ("export", i64::from(id)),
            move |backend| {
                backend.export_folder_invite_link(id, &folder.title, &folder.included_peers)
            },
            move |page, answer, _| match answer {
                Ok(url) => {
                    page.last_exported_link = Some((id, url.clone()));
                    page.to_copy = Some(url.clone());
                    Some(format!("Folder invite link copied: {url}"))
                }
                Err(raw) => user_error::export_chatlist_invite(&raw).into_text(),
            },
        );
    }

    /// What was clicked among the links of `folder`.
    fn change_links(
        &mut self,
        backend: &mut dyn SettingsBackend,
        folder: i32,
        action: FolderLinksAction,
    ) {
        let queue = SettingsQueue::Folders;
        // `None`: the links did not load.
        let shown = move |page: &mut Self, links: Option<Vec<FolderInviteLink>>| {
            if let Some(open) = page.links_of(folder) {
                open.loaded = true;
                open.links = links.unwrap_or_else(|| std::mem::take(&mut open.links));
            }
        };
        match action {
            FolderLinksAction::Close => self.close_links(),
            FolderLinksAction::Load => work::ask(
                self,
                backend,
                queue,
                LINKS,
                move |backend| backend.load_folder_invite_links(folder),
                move |page, answer, _| {
                    if let Err(raw) = &answer
                        && let Some(open) = page.links_of(folder)
                    {
                        open.error = Some(user_error::box_error("folder links", raw));
                    }
                    shown(page, answer.ok());
                    None
                },
            ),
            FolderLinksAction::Create { title, peers } => work::save(
                self,
                backend,
                queue,
                LINK,
                move |backend| {
                    let link = backend.create_folder_invite_link(folder, &title, &peers)?;
                    Ok((link.url, backend.folder_invite_links(folder)))
                },
                move |page, (url, links), is_open| {
                    shown(page, Some(links));
                    if !is_open {
                        return Some(format!("Folder link created: {url}"));
                    }
                    if let Some(open) = page.links_of(folder) {
                        open.show_list();
                    }
                    page.to_copy = Some(url.clone());
                    Some(format!("Folder link created & copied: {url}"))
                },
            ),
            FolderLinksAction::Edit { slug, title, peers } => work::save(
                self,
                backend,
                queue,
                LINK,
                move |backend| {
                    let (title, peers) = (Some(title.as_str()), Some(peers.as_slice()));
                    backend.edit_folder_invite_link(folder, &slug, title, peers)?;
                    Ok(backend.folder_invite_links(folder))
                },
                move |page, links, is_open| {
                    shown(page, Some(links));
                    if is_open && let Some(open) = page.links_of(folder) {
                        open.show_list();
                    }
                    Some("Folder invite link updated".to_owned())
                },
            ),
            FolderLinksAction::Delete(slug) => {
                let number = slug
                    .bytes()
                    .fold(0, |n: i64, b| n.wrapping_mul(31).wrapping_add(i64::from(b)));
                work::save(
                    self,
                    backend,
                    queue,
                    ("delete link", number),
                    move |backend| {
                        backend.delete_folder_invite_link(folder, &slug)?;
                        Ok(backend.folder_invite_links(folder))
                    },
                    move |page, links, _| {
                        shown(page, Some(links));
                        Some("Folder invite link deleted".to_owned())
                    },
                );
            }
            FolderLinksAction::CheckForChats => work::save(
                self,
                backend,
                queue,
                NEW_CHATS,
                move |backend| backend.check_folder_updates(folder),
                move |page, missing, is_open| {
                    let open = page.links_of(folder).filter(|_| is_open)?;
                    open.error = None;
                    open.selected_update_peers.clone_from(&missing);
                    open.pending_update_peers = (!missing.is_empty()).then_some(missing);
                    (open.pending_update_peers.is_none())
                        .then(|| "Shared folder is already up to date.".to_owned())
                },
            ),
            FolderLinksAction::AddChats(chats) => {
                let count = chats.len();
                work::save(
                    self,
                    backend,
                    queue,
                    NEW_CHATS,
                    move |backend| backend.join_folder_updates(folder, &chats),
                    move |page, (), _| {
                        if let Some(open) = page.links_of(folder) {
                            open.pending_update_peers = None;
                            open.selected_update_peers.clear();
                        }
                        Some(format!("Added {count} chat(s) from shared folder"))
                    },
                );
            }
        }
    }
}

/// Output emitted by [`render_folders_section`].
#[derive(Debug, Clone, Default)]
pub struct FoldersOutput {
    /// Vertical sidebar vs horizontal tabs layout toggled.
    pub toggled_folders_sidebar: bool,
    /// Optional toast message.
    pub toast: Option<String>,
}

/// Maps a [`FolderIcon`] to its real Telegram Desktop `tg_style::Icon` from `ui/filter_icons.style`.
#[must_use]
pub fn folder_style_icon(icon: FolderIcon) -> Icon {
    match icon {
        FolderIcon::Custom => st::folders_custom,
        FolderIcon::All => st::folders_all,
        FolderIcon::Unread => st::folders_unread,
        FolderIcon::Unmuted => st::folders_unmuted,
        FolderIcon::Bots => st::folders_bots,
        FolderIcon::Channels => st::folders_channels,
        FolderIcon::Groups => st::folders_groups,
        FolderIcon::Private => st::folders_private,
        FolderIcon::Work => st::folders_work,
        FolderIcon::Star => st::folders_favorite,
        FolderIcon::Book => st::folders_book,
        FolderIcon::Game => st::folders_game,
        FolderIcon::Cat => st::folders_cat,
        FolderIcon::Money => st::folders_money,
        FolderIcon::Light => st::folders_light,
        FolderIcon::Like => st::folders_like,
        FolderIcon::Note => st::folders_note,
        FolderIcon::Palette => st::folders_palette,
        FolderIcon::Travel => st::folders_travel,
        FolderIcon::Sport => st::folders_sport,
        FolderIcon::Study => st::folders_study,
        FolderIcon::Airplane => st::folders_airplane,
        FolderIcon::Crown => st::folders_crown,
        FolderIcon::Flower => st::folders_flower,
        FolderIcon::Home => st::folders_home,
        FolderIcon::Love => st::folders_love,
        FolderIcon::Mask => st::folders_mask,
        FolderIcon::Party => st::folders_party,
        FolderIcon::Trade => st::folders_trade,
        FolderIcon::Setup => st::folders_setup,
    }
}

/// Renders the Chat Folders (`settings_folders.cpp`) section.
pub fn render_folders_section(
    ui: &mut Ui,
    state: &mut FoldersState,
    core: &mut CoreSettings,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) -> FoldersOutput {
    let mut out = FoldersOutput::default();
    let pad_x = settings_row_pad_x();
    let folders = backend.folders();
    let missing = work::missing(backend, SettingsRead::Folders);
    out.toast = work::take_note(state, backend);
    if let Some(link) = state.to_copy.take() {
        ui.ctx().copy_text(link);
    }

    // Intro banner + Create Folder button.
    ui.add_space(10.0);
    settings_card(ui, colors, |ui| {
        ui.label(
            egui::RichText::new(strings::FOLDERS_ORGANIZE_TITLE)
                .font(font_id_from_style(st::semibold_font))
                .color(colors.color("windowBoldFg")),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(tr::lng_filters_about())
                .font(font_id_from_style(st::normal_font))
                .color(colors.color("windowSubTextFg")),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if RoundButton::new(
                &tr::lng_filters_create(),
                RoundButtonStyle::default_active(colors),
            )
            .show(ui)
            .clicked()
            {
                state.edit(ChatFolder::default());
            }
            if let Some(deleted) = state.last_deleted.clone() {
                ui.add_space(8.0);
                let restore_lbl = format!("{} '{}'", strings::STICKERS_RESTORE_BTN, deleted.title);
                if work::asking_button(
                    ui,
                    &restore_lbl,
                    RoundButtonStyle::default_light(colors),
                    state.work.is_busy(RESTORE),
                    true,
                    colors,
                ) {
                    state.restore(backend, deleted);
                }
            }
        });
    });

    // Inline EditFilterBox when creating or editing a folder.
    if state.editing.is_some() {
        ui.add_space(8.0);
        render_edit_filter_box(ui, state, backend, colors);
    }

    settings_divider(ui, None, colors);

    // My Folders list with reorder & delete controls.
    subsection_title(ui, strings::FOLDERS_MY_FOLDERS, colors);
    if folders.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(pad_x);
            ui.label(
                egui::RichText::new(missing.as_deref().unwrap_or(strings::FOLDERS_EMPTY))
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("windowSubTextFg")),
            );
        });
    } else {
        let mut reorder_swap: Option<(usize, usize)> = None;
        let mut delete_target: Option<ChatFolder> = None;
        let mut export_target: Option<ChatFolder> = None;
        let mut links_target: Option<ChatFolder> = None;
        let len = folders.len();

        for (idx, folder) in folders.iter().enumerate() {
            let w = ui.available_width().max(240.0);
            let h = 56.0;
            let (rect, row_hover) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
            if row_hover.hovered() {
                ui.painter()
                    .rect_filled(rect, CornerRadius::ZERO, colors.color("windowBgOver"));
            }

            // Real tdesktop folder icon inside rounded colored tile (reflecting tag color if set).
            let icon_rect = Rect::from_min_size(
                Pos2::new(rect.left() + 18.0, rect.center().y - 16.0),
                Vec2::splat(32.0),
            );
            let tile_bg = folder
                .color_index
                .map(folder_tag_color32)
                .unwrap_or_else(|| colors.color("windowBgActive"));
            ui.painter().rect_filled(
                icon_rect,
                CornerRadius::same(st::settings_icon_radius.scaled().clamp(4, 16) as u8),
                tile_bg,
            );
            paint_tinted_icon(
                ui.painter(),
                icon_rect.shrink(4.0),
                folder_style_icon(folder.icon),
                colors,
                Some(Color32::WHITE),
            );

            // Title & summary.
            let text_x = icon_rect.right() + 12.0;
            ui.painter().text(
                Pos2::new(text_x, rect.top() + 10.0),
                Align2::LEFT_TOP,
                &folder.title,
                font_id_from_style(st::semibold_font),
                colors.color("windowBoldFg"),
            );
            ui.painter().text(
                Pos2::new(text_x, rect.top() + 30.0),
                Align2::LEFT_TOP,
                folder.summary(),
                egui::FontId::new(12.0, tg_ui::fonts::family_regular()),
                colors.color("windowSubTextFg"),
            );

            // Inline icon action buttons on the right (Links / Export Invite Link / Up / Down / Delete).
            let mut btn_x = rect.right() - pad_x;
            let del_rect = Rect::from_min_size(
                Pos2::new(btn_x - 28.0, rect.center().y - 14.0),
                Vec2::splat(28.0),
            );
            let del_resp = ui.interact(
                del_rect,
                ui.scope_id().with(("folder_del", folder.id)),
                Sense::click(),
            );
            if del_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                ui.painter().circle_filled(
                    del_rect.center(),
                    14.0,
                    colors.color("attentionButtonBgOver"),
                );
            }
            paint_tinted_icon(
                ui.painter(),
                del_rect.shrink(4.0),
                st::menu_icon_delete_attention,
                colors,
                Some(colors.color("attentionButtonFg")),
            );
            if del_resp
                .on_hover_text(tr::lng_filters_remove_yes())
                .clicked()
            {
                delete_target = Some(folder.clone());
            }
            btn_x -= 34.0;

            let links_rect = Rect::from_min_size(
                Pos2::new(btn_x - 26.0, rect.center().y - 13.0),
                Vec2::splat(26.0),
            );
            let links_resp = ui.interact(
                links_rect,
                ui.scope_id().with(("folder_links", folder.id)),
                Sense::click(),
            );
            let links_a11y = format!("Manage Invite Links: {}", folder.title);
            links_resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, links_a11y.clone())
            });
            if links_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                ui.painter().circle_filled(
                    links_rect.center(),
                    13.0,
                    colors.color("lightButtonBgOver"),
                );
            }
            paint_tinted_icon(
                ui.painter(),
                links_rect.shrink(4.0),
                st::menu_icon_manage,
                colors,
                Some(colors.color("windowActiveTextFg")),
            );
            if links_resp.on_hover_text("Manage Invite Links").clicked() {
                links_target = Some(folder.clone());
            }
            btn_x -= 30.0;

            let exp_rect = Rect::from_min_size(
                Pos2::new(btn_x - 26.0, rect.center().y - 13.0),
                Vec2::splat(26.0),
            );
            let exp_resp = ui.interact(
                exp_rect,
                ui.scope_id().with(("folder_export_link", folder.id)),
                Sense::click(),
            );
            let exp_a11y = format!("Export Invite Link: {}", folder.title);
            exp_resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, exp_a11y.clone())
            });
            if exp_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                ui.painter()
                    .circle_filled(exp_rect.center(), 13.0, colors.color("windowBgOver"));
            }
            paint_tinted_icon(
                ui.painter(),
                exp_rect.shrink(3.0),
                st::menu_icon_link,
                colors,
                Some(colors.color("windowActiveTextFg")),
            );
            if exp_resp.on_hover_text("Export Invite Link").clicked() {
                export_target = Some(folder.clone());
            }
            btn_x -= 30.0;

            if idx + 1 < len {
                let dn_rect = Rect::from_min_size(
                    Pos2::new(btn_x - 24.0, rect.center().y - 12.0),
                    Vec2::splat(24.0),
                );
                let dn_resp = ui.interact(
                    dn_rect,
                    ui.scope_id().with(("folder_dn", folder.id)),
                    Sense::click(),
                );
                if dn_resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                paint_tinted_icon(
                    ui.painter(),
                    dn_rect.shrink(3.0),
                    st::menu_icon_expand,
                    colors,
                    Some(colors.color("windowSubTextFg")),
                );
                if dn_resp.clicked() {
                    reorder_swap = Some((idx, idx + 1));
                }
                btn_x -= 28.0;
            }
            if idx > 0 {
                let up_rect = Rect::from_min_size(
                    Pos2::new(btn_x - 24.0, rect.center().y - 12.0),
                    Vec2::splat(24.0),
                );
                let up_resp = ui.interact(
                    up_rect,
                    ui.scope_id().with(("folder_up", folder.id)),
                    Sense::click(),
                );
                if up_resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                paint_tinted_icon(
                    ui.painter(),
                    up_rect.shrink(3.0),
                    st::menu_icon_collapse,
                    colors,
                    Some(colors.color("windowSubTextFg")),
                );
                if up_resp.clicked() {
                    reorder_swap = Some((idx, idx - 1));
                }
                btn_x -= 28.0;
            }

            // Clicking the non-button row body opens EditFilterBox without stealing clicks from inline action buttons.
            let body_rect = Rect::from_min_max(
                rect.min,
                Pos2::new(btn_x.max(rect.left() + 64.0), rect.bottom()),
            );
            let body_resp = ui.interact(
                body_rect,
                ui.scope_id().with(("folder_body", folder.id)),
                Sense::click(),
            );
            let body_a11y = format!("Edit Folder: {}", folder.title);
            body_resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, body_a11y.clone())
            });
            if body_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if body_resp.clicked()
                && delete_target.is_none()
                && reorder_swap.is_none()
                && export_target.is_none()
                && links_target.is_none()
            {
                state.edit(folder.clone());
            }
        }

        if let Some(target) = export_target {
            state.export_link(backend, target);
        }

        if let Some((_, ref url)) = state.last_exported_link {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(pad_x);
                ui.label(
                    egui::RichText::new(format!("Invite link: {url}"))
                        .font(egui::FontId::new(12.0, tg_ui::fonts::family_regular()))
                        .color(colors.color("windowActiveTextFg")),
                );
            });
        }

        if let Some(target) = links_target {
            state.open_links(target);
        }

        if let Some((a, b)) = reorder_swap {
            let mut ids: Vec<i32> = folders.iter().map(|f| f.id).collect();
            ids.swap(a, b);
            backend.reorder_folders(&ids);
        }
        if let Some(target) = delete_target {
            state.delete(backend, target);
        }
    }

    // Recommended / Suggested Folders.
    let suggested = backend.suggested_folders();
    if !suggested.is_empty() {
        settings_divider(ui, None, colors);
        subsection_title(ui, &tr::lng_filters_recommended(), colors);
        let mut accept_idx = None;
        let add_lbl = tr::lng_filters_recommended_add();
        for (idx, item) in suggested.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.add_space(pad_x);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(&item.folder.title)
                            .font(font_id_from_style(st::semibold_font))
                            .color(colors.color("windowBoldFg")),
                    );
                    ui.label(
                        egui::RichText::new(&item.description)
                            .font(egui::FontId::new(12.0, tg_ui::fonts::family_regular()))
                            .color(colors.color("windowSubTextFg")),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(pad_x);
                    if RoundButton::new(&add_lbl, RoundButtonStyle::default_active(colors))
                        .full_radius(true)
                        .show(ui)
                        .clicked()
                    {
                        accept_idx = Some(idx);
                    }
                });
            });
            ui.add_space(6.0);
        }
        if let Some(idx) = accept_idx {
            state.accept(backend, idx, suggested[idx].folder.title.clone());
        }
    }

    settings_divider(ui, None, colors);

    // Folder color tags toggle (`messages.toggleDialogFilterTags`).
    let mut tags_enabled = backend.folder_tags_enabled();
    if settings_toggle_row(
        ui,
        "Show Folder Tags",
        Some("Display colored folder name tags on chats in your chat list"),
        None,
        &mut tags_enabled,
        missing.is_none() && !state.work.is_busy(TAGS),
        colors,
    ) {
        state.show_tags(backend, tags_enabled);
    }

    settings_divider(ui, None, colors);

    // Folder Tabs layout preferences (`CoreSettings::chat_filters_horizontal` & `chat_filters_tabs_mode`).
    subsection_title(ui, &tr::lng_filters_view_subtitle(), colors);
    let mut top_bar = core.chat_filters_horizontal;
    if settings_toggle_row(
        ui,
        strings::FOLDERS_TABS_ON_TOP,
        Some(strings::FOLDERS_TABS_ON_TOP_SUBTITLE),
        None,
        &mut top_bar,
        true,
        colors,
    ) {
        core.chat_filters_horizontal = top_bar;
        out.toggled_folders_sidebar = true;
    }

    ui.add_space(4.0);
    // The tabs always show the name: the styles are not for a signed-in account yet.
    if !backend.is_signed_in_account() {
        settings_radio_row(
            ui,
            &mut core.chat_filters_tabs_mode,
            ChatsFiltersTabsMode::Default,
            &tr::lng_filters_tabs_default(),
            true,
            colors,
        );
        settings_radio_row(
            ui,
            &mut core.chat_filters_tabs_mode,
            ChatsFiltersTabsMode::TextAndIcons,
            &tr::lng_filters_tabs_text_icons(),
            true,
            colors,
        );
        settings_radio_row(
            ui,
            &mut core.chat_filters_tabs_mode,
            ChatsFiltersTabsMode::IconsOnly,
            &tr::lng_filters_tabs_icons(),
            true,
            colors,
        );
        settings_radio_row(
            ui,
            &mut core.chat_filters_tabs_mode,
            ChatsFiltersTabsMode::TextOnly,
            &tr::lng_filters_tabs_text(),
            true,
            colors,
        );
    }

    // Multi-link invite manager modal overlay (`boxes/folder_links.rs`).
    if let Some(links_box) = state.links_box.as_mut() {
        if matches!(links_box.view, FolderLinksView::List) {
            // The form was left before its answer.
            state.work.forget(LINK);
        }
        links_box.asks = LinksAsk {
            list: state.work.is_busy(LINKS),
            form: state.work.is_busy(LINK),
            chats: state.work.is_busy(NEW_CHATS),
        };
        let folder = links_box.filter_id;
        let (action, copied) = links_box.show_modal(ui, backend, colors);
        out.toast = out.toast.take().or(copied);
        if let Some(action) = action {
            state.change_links(backend, folder, action);
        }
    }

    ui.add_space(16.0);
    out
}

fn render_edit_filter_box(
    ui: &mut Ui,
    state: &mut FoldersState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let contacts = backend.contacts();
    let mut close = false;
    let mut save_candidate: Option<ChatFolder> = None;
    let mut export_target: Option<ChatFolder> = None;
    let mut links_target: Option<ChatFolder> = None;
    let busy = state.work.is_busy(CARD);

    if let Some(draft) = &mut state.editing {
        settings_card(ui, colors, |ui| {
            let heading = if draft.id == 0 {
                tr::lng_filters_new()
            } else {
                tr::lng_filters_edit()
            };
            ui.label(
                egui::RichText::new(heading)
                    .font(font_id_from_style(st::box_title_font))
                    .color(colors.color("windowBoldFg")),
            );
            ui.add_space(6.0);

            ui.scope(|ui| {
                work::lock_fields(ui, busy);
                ui.horizontal(|ui| {
                    // Current icon button that opens/toggles `FilterIconPanel` (`ui/filter_icon_panel.cpp`).
                    let (icon_btn_rect, icon_btn_resp) =
                        ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
                    icon_btn_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            format!("Choose Folder Icon ({})", draft.icon.label()),
                        )
                    });
                    if icon_btn_resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let tile_bg = if state.icon_panel_open {
                        colors.color("windowBgActive")
                    } else if icon_btn_resp.hovered() {
                        colors.color("windowBgOver")
                    } else {
                        colors.color("lightButtonBgOver")
                    };
                    ui.painter()
                        .rect_filled(icon_btn_rect, CornerRadius::same(8), tile_bg);
                    let icon_tint = if state.icon_panel_open {
                        Color32::WHITE
                    } else {
                        colors.color("windowActiveTextFg")
                    };
                    paint_tinted_icon(
                        ui.painter(),
                        icon_btn_rect.shrink(6.0),
                        folder_style_icon(draft.icon),
                        colors,
                        Some(icon_tint),
                    );
                    if icon_btn_resp.on_hover_text("Choose Folder Icon").clicked() {
                        state.icon_panel_open = !state.icon_panel_open;
                    }

                    ui.add_space(6.0);
                    InputField::single_line(
                        "folder_edit_title",
                        &mut draft.title,
                        &tr::lng_filters_new_name(),
                        InputFieldStyle::default_input(colors),
                    )
                    .max_length(MAX_FOLDER_TITLE_LEN)
                    .main_field()
                    .show(ui);
                });

                // `Ui::FilterIconPanel` (6-column x 5-row custom folder icon grid).
                if state.icon_panel_open {
                    ui.add_space(6.0);
                    if let Some(chosen) = render_filter_icon_panel(ui, draft.icon, colors) {
                        draft.icon = chosen;
                        state.icon_panel_open = false;
                    }
                }

                // Folder Tag Color swatch row (`0..7` + none).
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("Tag Color")
                        .font(font_id_from_style(st::semibold_font))
                        .color(colors.color("windowActiveTextFg")),
                );
                ui.horizontal(|ui| {
                    let (none_rect, none_resp) =
                        ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                    if none_resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    paint_folder_color_swatch(
                        ui.painter(),
                        none_rect,
                        None,
                        draft.color_index.is_none(),
                        colors.color("windowSubTextFg"),
                    );
                    if none_resp.on_hover_text("No tag color").clicked() {
                        draft.color_index = None;
                    }
                    for &(idx, _hex, name) in &FOLDER_TAG_COLORS {
                        let (sw_rect, sw_resp) =
                            ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                        if sw_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        paint_folder_color_swatch(
                            ui.painter(),
                            sw_rect,
                            Some(folder_tag_color32(idx)),
                            draft.color_index == Some(idx),
                            colors.color("windowBoldFg"),
                        );
                        if sw_resp.on_hover_text(name).clicked() {
                            draft.color_index = Some(idx);
                        }
                    }
                });

                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(tr::lng_filters_include())
                        .font(font_id_from_style(st::semibold_font))
                        .color(colors.color("windowActiveTextFg")),
                );
                settings_checkbox_row(
                    ui,
                    &mut draft.include_contacts,
                    &tr::lng_filters_type_contacts(),
                    true,
                    colors,
                );
                settings_checkbox_row(
                    ui,
                    &mut draft.include_non_contacts,
                    &tr::lng_filters_type_non_contacts(),
                    true,
                    colors,
                );
                settings_checkbox_row(
                    ui,
                    &mut draft.include_groups,
                    &tr::lng_filters_type_groups(),
                    true,
                    colors,
                );
                settings_checkbox_row(
                    ui,
                    &mut draft.include_channels,
                    &tr::lng_filters_type_channels(),
                    true,
                    colors,
                );
                settings_checkbox_row(
                    ui,
                    &mut draft.include_bots,
                    &tr::lng_filters_type_bots(),
                    true,
                    colors,
                );

                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(tr::lng_filters_exclude())
                        .font(font_id_from_style(st::semibold_font))
                        .color(colors.color("windowActiveTextFg")),
                );
                settings_checkbox_row(
                    ui,
                    &mut draft.exclude_muted,
                    &tr::lng_filters_type_no_muted(),
                    true,
                    colors,
                );
                settings_checkbox_row(
                    ui,
                    &mut draft.exclude_read,
                    &tr::lng_filters_type_no_read(),
                    true,
                    colors,
                );
                settings_checkbox_row(
                    ui,
                    &mut draft.exclude_archived,
                    &tr::lng_filters_type_no_archived(),
                    true,
                    colors,
                );

                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(strings::FOLDERS_INCLUDED_CHATS_SPECIFIC)
                        .font(font_id_from_style(st::semibold_font))
                        .color(colors.color("windowActiveTextFg")),
                );
                ui.horizontal_wrapped(|ui| {
                    for peer in &contacts {
                        let mut included = draft.included_peers.contains(&peer.id);
                        if ui.checkbox(&mut included, &peer.name).changed() {
                            if included {
                                draft.included_peers.push(peer.id);
                                draft.excluded_peers.retain(|&id| id != peer.id);
                            } else {
                                draft.included_peers.retain(|&id| id != peer.id);
                            }
                        }
                    }
                });
            });

            if let Some(err) = &state.editor_error {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(err)
                        .font(font_id_from_style(st::normal_font))
                        .color(colors.color("boxTextFgError")),
                );
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let save_btn_lbl = if draft.id == 0 {
                    tr::lng_filters_create_button()
                } else {
                    tr::lng_settings_save()
                };
                let style = RoundButtonStyle::default_active(colors);
                if work::asking_button(ui, &save_btn_lbl, style, busy, true, colors) {
                    save_candidate = Some(draft.clone());
                }
                if draft.id > 0 {
                    ui.add_space(8.0);
                    if RoundButton::new(
                        "Export Invite Link",
                        RoundButtonStyle::default_light(colors),
                    )
                    .show(ui)
                    .clicked()
                    {
                        export_target = Some(draft.clone());
                    }
                    ui.add_space(8.0);
                    if RoundButton::new(
                        "Manage Invite Links",
                        RoundButtonStyle::default_light(colors),
                    )
                    .show(ui)
                    .clicked()
                    {
                        links_target = Some(draft.clone());
                    }
                }
                ui.add_space(8.0);
                if RoundButton::new(&tr::lng_cancel(), RoundButtonStyle::default_light(colors))
                    .show(ui)
                    .clicked()
                {
                    close = true;
                }
            });
        });
    }

    if let Some(folder) = export_target {
        state.export_link(backend, folder);
    }
    if let Some(folder) = links_target {
        state.open_links(folder);
    }
    if let Some(candidate) = save_candidate {
        state.save(backend, candidate);
    }
    if close {
        state.close_editor();
    }
}

/// Renders Telegram Desktop's `Ui::FilterIconPanel` (6-column x 5-row custom folder icon grid).
///
/// Port origin: `Telegram/SourceFiles/ui/filter_icon_panel.cpp`.
pub fn render_filter_icon_panel(
    ui: &mut Ui,
    current: FolderIcon,
    colors: &dyn Colors,
) -> Option<FolderIcon> {
    let mut chosen = None;
    egui::Frame::NONE
        .fill(colors.color("dialogsBg"))
        .stroke(Stroke::new(1.0, colors.color("shadowFg")))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new("Choose an Icon")
                    .font(font_id_from_style(st::semibold_font))
                    .color(colors.color("windowSubTextFg")),
            );
            ui.add_space(6.0);
            for row in FolderIcon::ALL.chunks(FILTER_ICON_PANEL_COLUMNS) {
                ui.horizontal(|ui| {
                    for &icon in row {
                        let selected = current == icon;
                        let (tile, resp) =
                            ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
                        resp.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::Role::Button,
                                true,
                                selected,
                                icon.label(),
                            )
                        });
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let bg = if selected {
                            colors.color("windowBgActive")
                        } else if resp.hovered() {
                            colors.color("dialogsBgOver")
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter().rect_filled(
                            tile,
                            CornerRadius::same(
                                st::settings_icon_radius.scaled().clamp(4, 12) as u8,
                            ),
                            bg,
                        );
                        let tint = if selected {
                            Color32::WHITE
                        } else if resp.hovered() {
                            colors.color("windowBoldFg")
                        } else {
                            colors.color("windowSubTextFg")
                        };
                        paint_tinted_icon(
                            ui.painter(),
                            tile.shrink(6.0),
                            folder_style_icon(icon),
                            colors,
                            Some(tint),
                        );
                        if resp.on_hover_text(icon.label()).clicked() {
                            chosen = Some(icon);
                        }
                    }
                });
            }
        });
    chosen
}
