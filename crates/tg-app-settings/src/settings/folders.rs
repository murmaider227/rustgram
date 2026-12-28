//! Chat Folders (dialog filters) settings section, `EditFilterBox`, `FilterIconPanel`,
//! folder color tags toggle, and shareable multi-link invite manager integration.
//!
//! Port origin: `Telegram/SourceFiles/settings/sections/settings_folders.cpp`,
//! `Telegram/SourceFiles/boxes/filters/edit_filter_box.cpp`,
//! `Telegram/SourceFiles/ui/filter_icon_panel.cpp`,
//! and `Telegram/SourceFiles/boxes/filters/edit_filter_links.cpp`.

use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, Pos2, Rect, Sense, Stroke, Ui, Vec2,
};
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
    ChatFolder, FOLDER_TAG_COLORS, FolderIcon, FolderInviteLink, MAX_FOLDER_TITLE_LEN, PeerRef,
    SettingsBackend, SettingsQueue, SettingsRead,
};
use super::boxes::{BoxButton, Pressed, SettingsBox, box_error, box_row, confirm_box};
use super::people::{PeoplePicker, Picked, PickerLook, RowMark, person_row, visible_rows};
use super::privacy_box::link_row;
use super::strings;
use super::widgets::{
    paint_tinted_icon, settings_checkbox_row, settings_divider, settings_divider_text,
    settings_radio_row, settings_row, settings_row_pad_x, settings_toggle_row, subsection_title,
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
    /// The box that chooses the chats of the open folder.
    pub chats: Option<(ChatList, PeoplePicker)>,
    /// Active multi-link invite manager dialog (`EditFilterLinksBox`).
    pub links_box: Option<FolderLinksBoxState>,
    /// The folder with links that is asked about: "Are you sure?".
    pub asks_delete: Option<ChatFolder>,
    /// The box that asks which chats of a joined folder are left with it.
    leaving: Option<Leaving>,
    /// Last deleted folder held for quick Undo restoration.
    pub last_deleted: Option<ChatFolder>,
    /// Most recently exported shareable folder link `(folder_id, url)`.
    pub last_exported_link: Option<(i32, String)>,
    /// A link that came: it is copied while the page is still there.
    pub(super) to_copy: Option<String>,
    work: PageWork<Self>,
}

/// `ToggleChatsController` with `ToggleAction::Removing`.
#[derive(Debug, Clone)]
struct Leaving {
    folder: ChatFolder,
    /// The groups and channels of the folder; those the server suggests to leave come first.
    chats: Vec<PeerRef>,
    chosen: Vec<i64>,
    error: Option<String>,
}

/// The chats of a joined folder, and which of them are suggested to be left.
type Chats = (Vec<PeerRef>, Vec<i64>);

const LEAVE: Task = ("leave", 0);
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
        } else if task == LEAVE {
            if let Some(leaving) = &mut self.leaving {
                leaving.error = Some(text);
            }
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
        self.chats = None;
    }

    /// Opens the box of a new folder (`tg://settings/folders/create`).
    pub fn create(&mut self) {
        self.edit(ChatFolder::default());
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
                Some(page.deleted(folder))
            },
        );
    }

    /// Deletes a shared folder. When there are chats to leave with it, a box asks which
    /// (`RemoveComplexChatFilter::request`).
    fn delete_shared(&mut self, backend: &mut dyn SettingsBackend, folder: ChatFolder) {
        let id = folder.id;
        if self.work.is_busy(deleting(id)) {
            return;
        }
        work::ask(
            self,
            backend,
            SettingsQueue::Folders,
            deleting(id),
            move |backend| -> Result<Option<Chats>, String> {
                let mut chats = backend.chats_of_joined_folder(id);
                // Without an answer nothing is suggested.
                let suggested = backend.leave_folder_suggestions(id).unwrap_or_default();
                if chats.is_empty() {
                    backend.delete_folder(id)?;
                    return Ok(None);
                }
                chats.sort_by_key(|chat| !suggested.contains(&chat.id));
                let chosen = chats.iter().map(|chat| chat.id);
                let chosen = chosen.filter(|id| suggested.contains(id)).collect();
                Ok(Some((chats, chosen)))
            },
            move |page, answer, _| match answer {
                Err(raw) => Some(user_error::toast_error("folders", &raw)),
                Ok(Some((chats, chosen))) => {
                    page.leaving = Some(Leaving {
                        folder,
                        chats,
                        chosen,
                        error: None,
                    });
                    None
                }
                Ok(None) => Some(page.deleted(folder)),
            },
        );
    }

    /// Folder and note after it was deleted.
    fn deleted(&mut self, folder: ChatFolder) -> String {
        if self
            .editing
            .as_ref()
            .is_some_and(|open| open.id == folder.id)
        {
            self.close_editor();
        }
        let note = format!("{}: '{}'", tr::lng_filters_remove_yes(), folder.title);
        self.last_deleted = Some(folder);
        note
    }

    fn leave(&mut self, backend: &mut dyn SettingsBackend) {
        let Some(leaving) = &mut self.leaving else {
            return;
        };
        leaving.error = None;
        let (id, peers) = (leaving.folder.id, leaving.chosen.clone());
        let is_kept = peers.is_empty();
        let folder = leaving.folder.clone();
        work::save(
            self,
            backend,
            SettingsQueue::Folders,
            LEAVE,
            move |backend| backend.delete_folder_and_leave(id, &peers),
            move |page, (), is_open| {
                if is_open {
                    page.leaving = None;
                }
                let note = page.deleted(folder);
                if !is_kept {
                    // The chats do not come back with the folder.
                    page.last_deleted = None;
                }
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
    if link_row(ui, &tr::lng_filters_create(), colors) {
        state.edit(ChatFolder::default());
    }
    if let Some(deleted) = state.last_deleted.clone() {
        let busy = state.work.is_busy(RESTORE);
        let undo = format!("{} '{}'", tr::lng_proxy_menu_restore(), deleted.title);
        ui.scope(|ui| {
            work::lock_fields(ui, busy);
            if link_row(ui, &undo, colors) {
                state.restore(backend, deleted);
            }
        });
    }
    ui.add_space(6.0);
    settings_divider_text(ui, &tr::lng_filters_about(), colors);

    show_edit_box(ui.ctx(), state, backend, colors);
    show_delete_question(ui.ctx(), state, backend, colors);
    show_leaving(ui.ctx(), state, backend, colors);

    // My Folders list with reorder & delete controls.
    subsection_title(ui, &tr::lng_filters_subtitle(), colors);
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
            // `lng_filters_delete_sure`: "Restore" brings the folder back, but not its links.
            if target.has_own_links {
                state.asks_delete = Some(target);
            } else if target.shareable {
                state.delete_shared(backend, target);
            } else {
                state.delete(backend, target);
            }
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
        &tr::lng_filters_enable_tags(),
        Some(&tr::lng_filters_enable_tags_about()),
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
        &tr::lng_filters_horizontal(),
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

/// `FilterRowButton`, `markForRemoval`: a folder that is shared is deleted after a question.
fn show_delete_question(
    ctx: &Context,
    state: &mut FoldersState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    if state.asks_delete.is_none() {
        return;
    }
    let text = tr::lng_filters_delete_sure();
    let button = BoxButton::attention(tr::lng_box_delete());
    let pressed = confirm_box(ctx, "folder_delete", "", &text, button, |_| {}, colors);
    if pressed == Pressed::Nothing {
        return;
    }
    let folder = state.asks_delete.take();
    if pressed == Pressed::Button(0)
        && let Some(folder) = folder
    {
        state.delete_shared(backend, folder);
    }
}

/// `ProcessFilterRemove`: which chats of the folder are left with it.
fn show_leaving(
    ctx: &Context,
    state: &mut FoldersState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let busy = state.work.is_busy(LEAVE);
    let Some(leaving) = &mut state.leaving else {
        return;
    };
    let count = leaving.chosen.len();
    let done = if count == 0 {
        tr::lng_filters_by_link_remove_button()
    } else {
        tr::lng_filters_by_link_and_quit_button(count as i64)
    };
    let pressed = SettingsBox::new("folder_leave", tr::lng_filters_by_link_remove())
        .button(BoxButton::new(done).busy(busy))
        .button(BoxButton::new(tr::lng_cancel()))
        .show(
            ctx,
            colors,
            |_| {},
            |ui| {
                super::work::lock_fields(ui, busy);
                let sure = tr::lng_filters_by_link_remove_sure(&leaving.folder.title);
                settings_divider_text(ui, &sure, colors);
                let all = leaving.chats.len();
                let quit = tr::lng_filters_by_link_quit(all as i64);
                subsection_title(ui, &quit, colors);
                let is_all = count == all;
                let toggle = if is_all {
                    tr::lng_filters_by_link_deselect()
                } else {
                    tr::lng_filters_by_link_select()
                };
                if all > 1 && link_row(ui, &toggle, colors) {
                    let chats = leaving.chats.iter().filter(|_| !is_all);
                    leaving.chosen = chats.map(|chat| chat.id).collect();
                }
                let chats = &leaving.chats;
                visible_rows(
                    ui,
                    all,
                    |n| chats[n].id,
                    |ui, n| {
                        let chat = &chats[n];
                        let at = leaving.chosen.iter().position(|id| *id == chat.id);
                        let mark = RowMark::Check(at.is_some());
                        if person_row(ui, chat, None, mark, false, colors).is_some() {
                            match at {
                                Some(at) => drop(leaving.chosen.remove(at)),
                                None => leaving.chosen.push(chat.id),
                            }
                        }
                    },
                );
                settings_divider_text(ui, &tr::lng_filters_by_link_about_quit(), colors);
                box_error(ui, leaving.error.as_deref(), colors);
            },
        );
    if pressed == Pressed::Button(0) {
        state.leave(backend);
    } else if pressed.closes(1) {
        state.work.forget(LEAVE);
        state.leaving = None;
    }
}

/// `EditFilterBox`.
fn show_edit_box(
    ctx: &Context,
    state: &mut FoldersState,
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let busy = state.work.is_busy(CARD);
    let Some(draft) = &mut state.editing else {
        return;
    };
    let is_new = draft.id == 0;
    let (title, save) = if is_new {
        (tr::lng_filters_new(), tr::lng_filters_create_button())
    } else {
        (tr::lng_filters_edit(), tr::lng_settings_save())
    };
    let (mut exports, mut opens_links, mut picks) = (false, false, None);
    let icon_panel_open = &mut state.icon_panel_open;
    let error = state.editor_error.as_deref();
    let pressed = SettingsBox::new("folder_edit", title)
        .button(BoxButton::new(save).busy(busy))
        .button(BoxButton::new(tr::lng_cancel()))
        .show(
            ctx,
            colors,
            |ui| box_error(ui, error, colors),
            |ui| {
                work::lock_fields(ui, busy);
                box_row(ui, |ui| {
                    ui.horizontal(|ui| {
                        if icon_button(ui, draft.icon, *icon_panel_open, colors) {
                            *icon_panel_open = !*icon_panel_open;
                        }
                        ui.add_space(6.0);
                        let hint = tr::lng_filters_new_name();
                        let style = InputFieldStyle::default_input(colors);
                        InputField::single_line(
                            "folder_edit_title",
                            &mut draft.title,
                            &hint,
                            style,
                        )
                        .max_length(MAX_FOLDER_TITLE_LEN)
                        .main_field()
                        .show(ui);
                    });
                    if *icon_panel_open {
                        ui.add_space(6.0);
                        if let Some(chosen) = render_filter_icon_panel(ui, draft.icon, colors) {
                            draft.icon = chosen;
                            *icon_panel_open = false;
                        }
                    }
                });
                ui.add_space(8.0);

                subsection_title(ui, &tr::lng_filters_include(), colors);
                for (on, label) in [
                    (&mut draft.include_contacts, tr::lng_filters_type_contacts()),
                    (
                        &mut draft.include_non_contacts,
                        tr::lng_filters_type_non_contacts(),
                    ),
                    (&mut draft.include_groups, tr::lng_filters_type_groups()),
                    (&mut draft.include_channels, tr::lng_filters_type_channels()),
                    (&mut draft.include_bots, tr::lng_filters_type_bots()),
                ] {
                    settings_checkbox_row(ui, on, &label, true, colors);
                    ui.add_space(4.0);
                }
                let add = tr::lng_filters_add_chats();
                if chats_row(ui, &add, draft.included_peers.len(), colors) {
                    picks = Some(ChatList::Included);
                }
                ui.add_space(6.0);
                settings_divider_text(ui, &tr::lng_filters_include_about(), colors);

                ui.add_space(6.0);
                subsection_title(ui, &tr::lng_filters_exclude(), colors);
                for (on, label) in [
                    (&mut draft.exclude_muted, tr::lng_filters_type_no_muted()),
                    (&mut draft.exclude_read, tr::lng_filters_type_no_read()),
                    (
                        &mut draft.exclude_archived,
                        tr::lng_filters_type_no_archived(),
                    ),
                ] {
                    settings_checkbox_row(ui, on, &label, true, colors);
                    ui.add_space(4.0);
                }
                let add = tr::lng_filters_remove_chats();
                if chats_row(ui, &add, draft.excluded_peers.len(), colors) {
                    picks = Some(ChatList::Excluded);
                }
                ui.add_space(6.0);
                settings_divider_text(ui, &tr::lng_filters_exclude_about(), colors);

                ui.add_space(6.0);
                subsection_title(ui, &tr::lng_filters_tag_color_subtitle(), colors);
                box_row(ui, |ui| tag_colors(ui, &mut draft.color_index, colors));
                ui.add_space(6.0);
                settings_divider_text(ui, &tr::lng_filters_tag_color_about(), colors);

                if !is_new {
                    ui.add_space(6.0);
                    subsection_title(ui, &tr::lng_filters_link(), colors);
                    exports = link_row(ui, &tr::lng_filters_link_create(), colors);
                    opens_links = link_row(ui, &tr::lng_filters_link_has(), colors);
                    ui.add_space(6.0);
                    settings_divider_text(ui, &tr::lng_filters_link_about(), colors);
                }
            },
        );
    let folder = draft.clone();
    if let Some(list) = picks {
        let chosen = list.of(draft).clone();
        state.chats = Some((list, PeoplePicker::new(chosen, None)));
    }
    if exports {
        state.export_link(backend, folder);
    } else if opens_links {
        state.open_links(folder);
    } else {
        match pressed {
            Pressed::Button(0) => state.save(backend, folder),
            // One step at a time: the icons go first.
            Pressed::Back if state.icon_panel_open => state.icon_panel_open = false,
            pressed if pressed.closes(1) => state.close_editor(),
            _ => {}
        }
    }
    show_chats_box(ctx, state, backend, colors);
}

/// The two lists of chats of a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatList {
    /// Always in the folder.
    Included,
    /// Never in it.
    Excluded,
}

impl ChatList {
    const fn of(self, folder: &mut ChatFolder) -> &mut Vec<i64> {
        match self {
            Self::Included => &mut folder.included_peers,
            Self::Excluded => &mut folder.excluded_peers,
        }
    }
}

/// `EditFilterChatsListController`: the chats of the open folder.
fn show_chats_box(
    ctx: &Context,
    state: &mut FoldersState,
    backend: &dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let (Some((list, picker)), Some(draft)) = (&mut state.chats, &mut state.editing) else {
        state.chats = None;
        return;
    };
    let look = PickerLook {
        id: "folder_chats",
        title: match list {
            ChatList::Included => tr::lng_filters_include_title(),
            ChatList::Excluded => tr::lng_filters_exclude_title(),
        },
        done: tr::lng_settings_save(),
        busy: false,
        error: None,
    };
    let all = backend.contacts();
    let picked = picker.show(ctx, &look, &all, &[], colors);
    if picked == Picked::Saved {
        let chosen = std::mem::take(&mut picker.chosen);
        let other = match list {
            ChatList::Included => ChatList::Excluded,
            ChatList::Excluded => ChatList::Included,
        };
        other.of(draft).retain(|id| !chosen.contains(id));
        *list.of(draft) = chosen;
    }
    if picked != Picked::Nothing {
        state.chats = None;
    }
}

fn chats_row(ui: &mut Ui, title: &str, count: usize, colors: &dyn Colors) -> bool {
    let value = (count > 0).then(|| tr::lng_filters_chats_count(count as i64));
    settings_row(
        ui,
        title,
        None,
        value.as_deref(),
        None,
        false,
        false,
        colors,
    )
    .clicked()
}

/// The button with the icon of the folder that opens `Ui::FilterIconPanel`.
fn icon_button(ui: &mut Ui, icon: FolderIcon, is_open: bool, colors: &dyn Colors) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    response.widget_info(|| {
        let label = format!("Choose Folder Icon ({})", icon.label());
        egui::WidgetInfo::labeled(egui::Role::Button, true, label)
    });
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let (back, tint) = if is_open {
        (colors.color("windowBgActive"), Color32::WHITE)
    } else if response.hovered() {
        (
            colors.color("windowBgOver"),
            colors.color("windowActiveTextFg"),
        )
    } else {
        (
            colors.color("lightButtonBgOver"),
            colors.color("windowActiveTextFg"),
        )
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), back);
    let place = rect.shrink(6.0);
    paint_tinted_icon(
        ui.painter(),
        place,
        folder_style_icon(icon),
        colors,
        Some(tint),
    );
    response
        .on_hover_text(tr::lng_filters_icon_header())
        .clicked()
}

/// The colors of the tag, and none.
fn tag_colors(ui: &mut Ui, chosen: &mut Option<u8>, colors: &dyn Colors) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let none = std::iter::once((None, tr::lng_filters_tag_color_no()));
        let some = FOLDER_TAG_COLORS.iter();
        let some = some.map(|(index, _, name)| (Some(*index), (*name).to_owned()));
        for (color, name) in none.chain(some) {
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
            if response.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let ring = if color.is_none() {
                "windowSubTextFg"
            } else {
                "windowBoldFg"
            };
            let fill = color.map(folder_tag_color32);
            let is_chosen = *chosen == color;
            paint_folder_color_swatch(ui.painter(), rect, fill, is_chosen, colors.color(ring));
            if response.on_hover_text(name).clicked() {
                *chosen = color;
            }
        }
    });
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
                egui::RichText::new(tr::lng_filters_icon_header())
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
