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
use tg_ui::stand_in::{Colors, IconButtonStyle, InputFieldStyle, RoundButtonStyle};
use tg_ui::text::RichText;
use tg_ui::tg_style::{Icon, st};
use tg_ui::theme::resolve_color_ref;
use tg_ui::widgets::buttons::{IconButton, RoundButton, compute_round_button_width};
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
    SETTINGS_LIST_SKIP, paint_tinted_icon, settings_checkbox_row, settings_divider_text,
    settings_locked_toggle_row, settings_radio_row, settings_row, settings_row_pad_x,
    settings_section_divider, settings_toggle_row, subsection_title,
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
    /// A switch of Telegram Premium was clicked without it.
    pub open_premium: bool,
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

    show_edit_box(ui.ctx(), state, backend, colors);
    show_delete_question(ui.ctx(), state, backend, colors);
    show_leaving(ui.ctx(), state, backend, colors);

    show_top_picture(ui, colors);

    // 1. My folders (`BuildFoldersListSection`).
    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &tr::lng_filters_subtitle(), colors);
    if let Some(missing) = &missing
        && folders.is_empty()
    {
        ui.horizontal(|ui| {
            ui.add_space(pad_x);
            ui.label(
                egui::RichText::new(missing)
                    .font(font_id_from_style(st::normal_font))
                    .color(colors.color("windowSubTextFg")),
            );
        });
    }
    show_folder_rows(ui, state, &folders, backend, colors);
    if create_folder_row(ui, &tr::lng_filters_create(), colors) {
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
    if let Some((_, url)) = &state.last_exported_link {
        settings_divider_text(ui, &format!("Invite link: {url}"), colors);
    }

    // 2. Recommended folders (`SetupRecommendedSection`).
    ui.add_space(SETTINGS_LIST_SKIP);
    let suggested = backend.suggested_folders();
    if !suggested.is_empty() {
        settings_section_divider(ui, colors);
        ui.add_space(SETTINGS_LIST_SKIP);
        subsection_title(ui, &tr::lng_filters_recommended(), colors);
        let mut accepted = None;
        for (index, item) in suggested.iter().enumerate() {
            if suggested_row(ui, &item.folder.title, &item.description, colors) {
                accepted = Some(index);
            }
        }
        if let Some(index) = accepted {
            state.accept(backend, index, suggested[index].folder.title.clone());
        }
        ui.add_space(SETTINGS_LIST_SKIP);
    }

    // 3. The tags (`BuildTagsSection`).
    let has_premium = backend.am_premium();
    if has_premium || tg_ui::premium_sold::premium_sold(ui.ctx()).possible {
        settings_section_divider(ui, colors);
        ui.add_space(SETTINGS_LIST_SKIP);
        let tags = tr::lng_filters_enable_tags();
        if has_premium {
            let mut is_on = backend.folder_tags_enabled();
            let is_known = missing.is_none() && !state.work.is_busy(TAGS);
            if settings_toggle_row(ui, &tags, None, None, &mut is_on, is_known, colors) {
                state.show_tags(backend, is_on);
            }
        } else if settings_locked_toggle_row(ui, &tags, colors) {
            out.open_premium = true;
        }
        ui.add_space(SETTINGS_LIST_SKIP);
        if has_premium {
            settings_divider_text(ui, &tr::lng_filters_enable_tags_about(), colors);
        } else if premium_about(ui, colors) {
            out.open_premium = true;
        }
    } else {
        settings_section_divider(ui, colors);
    }

    // 4. Where the tabs are (`BuildViewSection`).
    ui.add_space(SETTINGS_LIST_SKIP);
    subsection_title(ui, &tr::lng_filters_view_subtitle(), colors);
    let before = core.chat_filters_horizontal;
    let places = [
        (false, tr::lng_filters_vertical()),
        (true, tr::lng_filters_horizontal()),
    ];
    for (is_top, label) in places {
        let place = &mut core.chat_filters_horizontal;
        settings_radio_row(ui, place, is_top, &label, true, colors);
    }
    out.toggled_folders_sidebar = core.chat_filters_horizontal != before;

    // The tabs always show the name: the styles are not for a signed-in account yet.
    if !backend.is_signed_in_account() {
        ui.add_space(SETTINGS_LIST_SKIP);
        subsection_title(ui, &tr::lng_filters_tabs_subtitle(), colors);
        let modes = [
            (
                ChatsFiltersTabsMode::Default,
                tr::lng_filters_tabs_default(),
            ),
            (ChatsFiltersTabsMode::TextOnly, tr::lng_filters_tabs_text()),
            (
                ChatsFiltersTabsMode::TextAndIcons,
                tr::lng_filters_tabs_text_icons(),
            ),
            (
                ChatsFiltersTabsMode::IconsOnly,
                tr::lng_filters_tabs_icons(),
            ),
        ];
        for (mode, label) in modes {
            let current = &mut core.chat_filters_tabs_mode;
            settings_radio_row(ui, current, mode, &label, true, colors);
        }
    }
    ui.add_space(SETTINGS_LIST_SKIP * 2.0);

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

    out
}

/// `BuildTopContent`: the picture of folders and what they are for, on gray.
fn show_top_picture(ui: &mut Ui, colors: &dyn Colors) {
    let picture = st::settings_filter_icon_padding;
    let text = st::settings_filter_divider_label_padding;
    let side = st::settings_filter_icon_size.scaled() as f32;
    let font = font_id_from_style(st::settings_filter_divider_label.style.font);
    let color = resolve_color_ref(st::settings_filter_divider_label.text_fg, colors);
    let width = ui.available_width();
    let about = tr::lng_filters_about();
    let lay = |max: f32| {
        let mut job =
            egui::text::LayoutJob::simple(about.clone(), font.clone(), color, max.max(1.0));
        job.halign = egui::Align::Center;
        ui.painter().layout_job(job)
    };
    // `setTryMakeSimilarLines`: the narrowest text with as many lines as the widest one.
    let widest = lay(width - 2.0 * settings_row_pad_x());
    let lines = widest.rows.len();
    let (mut low, mut high) = (0.0, widest.size().x.ceil());
    while high - low > 1.0 {
        let middle = (low + high) / 2.0;
        if lay(middle).rows.len() > lines {
            low = middle;
        } else {
            high = middle;
        }
    }
    let label = lay(high);
    let picture_top = picture.top.scaled() as f32;
    let label_top = picture_top + side + picture.bottom.scaled() as f32 + text.top.scaled() as f32;
    let height = label_top + label.size().y + text.bottom.scaled() as f32;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    tg_ui::widgets::labels::paint_box_divider(ui.painter(), rect, colors);
    let center = rect.center().x.round();
    let place = Rect::from_min_size(
        Pos2::new(center - side / 2.0, rect.top() + picture_top),
        Vec2::splat(side),
    );
    super::animation::show(ui, place, "settings_folders", super::animation::FOLDERS);
    let at = Pos2::new(center, rect.top() + label_top);
    ui.painter().galley(at, label, color);
}

/// "Create new folder" (`st::settingsButtonActive` with `st::settingsIconAdd` on a disk).
fn create_folder_row(ui: &mut Ui, label: &str, colors: &dyn Colors) -> bool {
    let style = &st::settings_button_active;
    let padding = style.padding;
    let height = (padding.top.scaled() + style.height.scaled() + padding.bottom.scaled()) as f32;
    let size = Vec2::new(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if response.hovered() || response.has_focus() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        let over = resolve_color_ref(style.text_bg_over, colors);
        ui.painter().rect_filled(rect, CornerRadius::ZERO, over);
    }
    let icon = folder_icon_rect(rect);
    ui.painter().circle_filled(
        icon.center(),
        icon.width() / 2.0,
        colors.color("windowBgActive"),
    );
    paint_tinted_icon(ui.painter(), icon, st::settings_icon_add, colors, None);
    ui.painter().text(
        Pos2::new(
            rect.left() + padding.left.scaled() as f32,
            rect.top() + padding.top.scaled() as f32,
        ),
        Align2::LEFT_TOP,
        label,
        font_id_from_style(style.style.font),
        resolve_color_ref(style.text_fg, colors),
    );
    response.clicked()
}

/// Where the icon of a row of this page is: `st::settingsIconAdd` at the left of the row.
fn folder_icon_rect(row: Rect) -> Rect {
    let size = st::settings_icon_add
        .scaled_size()
        .map_or(Vec2::splat(24.0), |size| {
            Vec2::new(size.width as f32, size.height as f32)
        });
    let left = row.left() + st::settings_button_active.icon_left.scaled() as f32;
    let top = row.top() + ((row.height() - size.y) / 2.0).floor();
    Rect::from_min_size(Pos2::new(left, top), size)
}

/// The two lines of a folder (`FilterRowButton::paintEvent`), up to `right`.
fn paint_folder_lines(
    ui: &Ui,
    corner: Pos2,
    right: f32,
    title: &str,
    status: &str,
    colors: &dyn Colors,
) {
    let top = st::contacts_padding.top.scaled();
    let lines = [
        (
            title,
            st::contacts_name_style.font,
            colors.color("contactsNameFg"),
            top + st::contacts_name_top.scaled(),
        ),
        (
            status,
            st::contacts_status_font,
            colors.color("contactsStatusFg"),
            top + st::contacts_status_top.scaled(),
        ),
    ];
    for (text, font, color, y) in lines {
        let font = font_id_from_style(font);
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width((right - corner.x).max(1.0));
        let galley = ui.painter().layout_job(job);
        let place = corner + Vec2::new(0.0, y as f32);
        ui.painter().galley(place, galley, color);
    }
}

/// A recommended folder with its "Add" button; `true` when that was clicked.
fn suggested_row(ui: &mut Ui, title: &str, about: &str, colors: &dyn Colors) -> bool {
    let height = st::default_peer_list_item.height.scaled() as f32;
    let size = Vec2::new(ui.available_width(), height);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let style = RoundButtonStyle::from_tg(&st::settings_filter_add_recommended, colors);
    let label = tr::lng_filters_recommended_add();
    let font = style.style.font.font_id();
    let text = ui
        .painter()
        .layout_no_wrap(label.clone(), font, style.text_fg);
    let width = compute_round_button_width(text.size().x, &style, None);
    let right = st::contacts_padding.right.scaled() + st::contacts_check_position.x.scaled();
    let corner = Pos2::new(
        (rect.right() - right as f32 - width).round(),
        rect.top() + ((height - style.height) / 2.0).floor(),
    );
    let place = Rect::from_min_size(corner, Vec2::new(width, style.height));
    let left = rect.left() + st::default_subsection_title_padding.left.scaled() as f32;
    let lines = Pos2::new(left, rect.top());
    paint_folder_lines(ui, lines, corner.x, title, about, colors);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(place).id_salt(title));
    RoundButton::new(&label, style)
        .full_radius(true)
        .show(&mut child)
        .clicked()
}

/// The folders themselves: a click edits one, the bin deletes it, a drag moves it
/// (`Ui::VerticalLayoutReorder`), the right button has its links.
fn show_folder_rows(
    ui: &mut Ui,
    state: &mut FoldersState,
    folders: &[ChatFolder],
    backend: &mut dyn SettingsBackend,
    colors: &dyn Colors,
) {
    let height = st::default_peer_list_item.height.scaled() as f32;
    let has_tags = backend.folder_tags_enabled() && backend.am_premium();
    let mut deleted = None;
    let mut moved = None;
    for (index, folder) in folders.iter().enumerate() {
        let size = Vec2::new(ui.available_width(), height);
        let (place, _) = ui.allocate_exact_size(size, Sense::hover());
        let id = ui.scope_id().with(("folder_body", folder.id));
        let row = ui
            .interact(place, id, Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        let name = format!("Edit Folder: {}", folder.title);
        row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));

        // While it is dragged the row follows the pointer.
        let is_dragged = row.dragged() && folders.len() > 1;
        let origin = ui.input(|i| i.pointer.press_origin());
        let shift = match (origin, row.interact_pointer_pos()) {
            (Some(from), Some(now)) if is_dragged || row.drag_stopped() => now.y - from.y,
            _ => 0.0,
        };
        if row.drag_stopped() && folders.len() > 1 {
            let steps = (shift / height).round() as isize;
            let last = folders.len() as isize - 1;
            let to = (index as isize + steps).clamp(0, last) as usize;
            if to != index {
                moved = Some((index, to));
            }
        }
        let rect = place.translate(Vec2::new(0.0, if is_dragged { shift } else { 0.0 }));
        let mut builder = egui::UiBuilder::new().max_rect(rect);
        if is_dragged {
            builder = builder.layer_id(egui::LayerId::new(egui::Order::Tooltip, id));
        }
        let mut look = ui.new_child(builder);

        let bin_style = IconButtonStyle::from_tg(&st::filters_remove, colors);
        let skipped = st::contacts_padding.right.scaled() + st::contacts_check_position.x.scaled()
            - st::stickers_remove_skip.scaled();
        let bin = Rect::from_min_size(
            Pos2::new(
                rect.right() - skipped as f32 - bin_style.width,
                rect.top() + ((height - bin_style.height) / 2.0).floor(),
            ),
            Vec2::new(bin_style.width, bin_style.height),
        );
        let is_over = row.hovered() || is_dragged || row.has_focus();
        let fill = colors.color(if is_over { "windowBgOver" } else { "windowBg" });
        look.painter().rect_filled(rect, CornerRadius::ZERO, fill);

        let icon = folder_style_icon(folder.icon);
        let icon_rect = folder_icon_rect(rect);
        if let Ok(natural) = icon.scaled_size() {
            // The picture without the space for the counter of the side bar.
            let natural = Vec2::new(natural.width as f32, natural.height as f32);
            let scale = icon_rect.width() / (natural.x - 9.0).max(1.0);
            let center = Pos2::new(icon_rect.center().x, rect.center().y);
            let scaled = Rect::from_center_size(center, natural * scale);
            let color = colors.color(if is_over {
                "activeButtonBgOver"
            } else {
                "activeButtonBg"
            });
            paint_tinted_icon(look.painter(), scaled, icon, colors, Some(color));
        }
        let mut right = bin.left();
        if let Some(color) = folder.color_index.filter(|_| has_tags) {
            let side = (height / 3.0).floor();
            let skip = st::contacts_check_position.x.scaled() as f32;
            let center = Pos2::new(bin.left() - skip - side / 2.0, rect.center().y);
            let color = folder_tag_color32(color);
            look.painter().circle_filled(center, side / 2.0, color);
            right = center.x - side / 2.0;
        }
        let left = rect.left() + st::settings_button_active.padding.left.scaled() as f32;
        let status = folder.summary();
        let lines = Pos2::new(left, rect.top());
        paint_folder_lines(&look, lines, right, &folder.title, &status, colors);

        let mut bin_ui = look.new_child(egui::UiBuilder::new().max_rect(bin).id_salt(folder.id));
        let bin = IconButton::from_tg_style(&st::filters_remove, colors)
            .accessible_name(format!("Delete Folder: {}", folder.title))
            .show(&mut bin_ui);
        if bin.clicked() {
            deleted = Some(folder.clone());
        } else if row.clicked() {
            state.edit(folder.clone());
        }
        row.context_menu(|ui| {
            if ui.button(tr::lng_group_invite_copy()).clicked() {
                state.export_link(backend, folder.clone());
                ui.close();
            }
            if ui.button("Manage Invite Links").clicked() {
                state.open_links(folder.clone());
                ui.close();
            }
        });
    }
    if let Some((from, to)) = moved {
        let mut ids: Vec<i32> = folders.iter().map(|folder| folder.id).collect();
        let id = ids.remove(from);
        ids.insert(to, id);
        backend.reorder_folders(&ids);
    }
    if let Some(folder) = deleted {
        // `lng_filters_delete_sure`: "Restore" brings the folder back, but not its links.
        if folder.has_own_links {
            state.asks_delete = Some(folder);
        } else if folder.shareable {
            state.delete_shared(backend, folder);
        } else {
            state.delete(backend, folder);
        }
    }
}

/// `lng_filters_enable_tags_about_premium`; `true` when the link was clicked.
fn premium_about(ui: &mut Ui, colors: &dyn Colors) -> bool {
    let link = tr::lng_effect_premium_link();
    let text = tr::lng_filters_enable_tags_about_premium(&link).replace("**", "");
    let text = match text.split_once(&link) {
        Some((before, after)) => RichText::new()
            .push_plain(before)
            .push_link(&link, "internal:premium")
            .push_plain(after),
        None => RichText::plain(text),
    };
    super::widgets::settings_divider_rich_text(ui, text, colors)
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

/// The box of a new folder outside of the settings (`AddCreateFilterAction`).
#[derive(Debug, Default)]
pub struct NewFolderBox {
    state: FoldersState,
}

/// What [`NewFolderBox::show`] tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownFolderBox {
    /// Whether the box stays.
    pub is_open: bool,
    /// A note to show.
    pub note: Option<String>,
}

impl NewFolderBox {
    /// A folder that begins with `chats`.
    #[must_use]
    pub fn new(chats: Vec<i64>) -> Self {
        let mut state = FoldersState::default();
        state.edit(ChatFolder {
            included_peers: chats,
            ..ChatFolder::default()
        });
        Self { state }
    }

    /// Draws the box over the window.
    pub fn show(
        &mut self,
        ctx: &Context,
        backend: &mut dyn SettingsBackend,
        colors: &dyn Colors,
    ) -> ShownFolderBox {
        let note = work::take_note(&mut self.state, backend);
        show_edit_box(ctx, &mut self.state, backend, colors);
        ShownFolderBox {
            is_open: self.state.editing.is_some(),
            note,
        }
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
