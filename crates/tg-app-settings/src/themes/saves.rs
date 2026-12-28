//! What the theme studio saves, and what it does with the answers.

use std::collections::HashMap;
use std::sync::Arc;

use egui::Context;
use image::RgbaImage;
use tg_app_core::user_error;
use tg_theme::EmbeddedType;

use super::backend::{
    ChatThemeChoice, CloudBaseTheme, CloudThemeInstallRequest, CloudThemeRecord, CloudThemesResult,
    CloudWallPaperRecord, CloudWallPapersResult, ShareThemeChoice, ThemesBackend, WallPaperLookup,
};
use super::background_picker::{BackgroundApplyScope, encode_jpeg};
use super::chat_background::BackgroundConfig;
use super::chat_theme_picker::UNIQUE_GIFT_THEMES_PAGE_LIMIT;
use super::loaded::LoadedTheme;
use super::work::{Listed, Note, Part, Queue, Task};
use super::{StudioThemeChange, ThemesStudio, ThemesTab, link};

/// How a chat looks in the studio: its own wallpaper and its theme.
pub(super) type Look = (Option<BackgroundConfig>, Option<ChatThemeChoice>);

/// One half of a [`Look`]. Each is saved, refused and taken back by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Side {
    Wallpaper,
    Theme,
}

/// A theme brings its wallpaper along.
const THEME_SIDES: &[Side] = &[Side::Theme, Side::Wallpaper];

/// Half of the look of a chat that is being saved.
struct SavingLook {
    /// The look the server has; only this half of it counts.
    known: Look,
    newest: u64,
    waiting: u32,
}

/// Chats whose look is being saved.
#[derive(Default)]
pub(super) struct SavingLooks {
    chats: HashMap<(i64, Side), SavingLook>,
    last_number: u64,
}

/// A change of the look of a chat that waits for its answer.
#[derive(Clone, Copy)]
struct LookChange {
    peer_id: i64,
    sides: &'static [Side],
    number: u64,
}

impl SavingLooks {
    /// The chat gets another look; `before` is the one it had.
    fn begin(&mut self, peer_id: i64, sides: &'static [Side], before: &Look) -> LookChange {
        self.last_number += 1;
        for side in sides {
            let saving = self.chats.entry((peer_id, *side)).or_insert(SavingLook {
                known: before.clone(),
                newest: 0,
                waiting: 0,
            });
            saving.newest = self.last_number;
            saving.waiting += 1;
        }
        LookChange {
            peer_id,
            sides,
            number: self.last_number,
        }
    }

    /// The answer to a change. Returns what goes back: the refused halves nobody changed since.
    fn end(&mut self, change: LookChange, saved: Option<&Look>) -> Vec<(Side, Look)> {
        let mut back = Vec::new();
        for &side in change.sides {
            let Some(saving) = self.chats.get_mut(&(change.peer_id, side)) else {
                continue;
            };
            match saved {
                Some(look) => saving.known = look.clone(),
                None if saving.newest == change.number => back.push((side, saving.known.clone())),
                None => {}
            }
            saving.waiting -= 1;
            if saving.waiting == 0 {
                self.chats.remove(&(change.peer_id, side));
            }
        }
        back
    }

    /// Whether something about the look of this chat is on its way.
    pub(super) fn is_saving(&self, peer_id: i64) -> bool {
        self.chats.keys().any(|(peer, _)| *peer == peer_id)
    }
}

/// A wallpaper on its way to the server.
pub(super) struct BackgroundRequest {
    record: CloudWallPaperRecord,
    /// A photo that is not at the server yet.
    photo: Option<Arc<RgbaImage>>,
    scope: BackgroundApplyScope,
}

impl BackgroundRequest {
    /// Sends the photo first, if there is one. Returns what it became, also when the rest failed.
    pub fn send(
        &self,
        backend: &dyn ThemesBackend,
    ) -> (Option<CloudWallPaperRecord>, Result<(), String>) {
        self.send_photo_and(backend, |record| match self.scope {
            BackgroundApplyScope::AllChats => backend.install_wallpaper(record),
            BackgroundApplyScope::SingleChat { peer_id, for_both } => {
                backend.set_chat_wallpaper(peer_id, Some(record), for_both, false, None)
            }
        })
    }

    /// Adds the wallpaper to those of the account, with its photo first.
    fn keep(
        &self,
        backend: &dyn ThemesBackend,
    ) -> (Option<CloudWallPaperRecord>, Result<(), String>) {
        self.send_photo_and(backend, |record| backend.save_wallpaper(record, false))
    }

    fn send_photo_and(
        &self,
        backend: &dyn ThemesBackend,
        next: impl FnOnce(&CloudWallPaperRecord) -> Result<(), String>,
    ) -> (Option<CloudWallPaperRecord>, Result<(), String>) {
        let for_chat = matches!(self.scope, BackgroundApplyScope::SingleChat { .. });
        let mut uploaded = None;
        if let Some(jpeg) = self.photo.as_deref().and_then(encode_jpeg) {
            match backend.upload_wallpaper(&jpeg, "image/jpeg", for_chat, &self.record) {
                Ok(record) => uploaded = Some(record),
                Err(raw) => return (None, Err(raw)),
            }
        }
        let result = next(uploaded.as_ref().unwrap_or(&self.record));
        (uploaded, result)
    }
}

/// The base theme an account is told for a built-in one.
fn base_theme(kind: EmbeddedType) -> CloudBaseTheme {
    match kind {
        EmbeddedType::Default => CloudBaseTheme::Classic,
        EmbeddedType::DayBlue => CloudBaseTheme::Day,
        EmbeddedType::Night => CloudBaseTheme::Tinted,
        EmbeddedType::NightGreen => CloudBaseTheme::Night,
    }
}

pub(super) fn install_embedded_request(kind: EmbeddedType) -> CloudThemeInstallRequest {
    CloudThemeInstallRequest {
        dark: kind.is_dark(),
        theme_id: None,
        slug: None,
        base_theme: Some(base_theme(kind)),
    }
}

pub(super) fn install_request(record: &CloudThemeRecord, dark: bool) -> CloudThemeInstallRequest {
    CloudThemeInstallRequest {
        dark,
        theme_id: (record.theme.id != 0).then_some((record.theme.id, record.theme.access_hash)),
        slug: (!record.theme.slug.is_empty()).then(|| record.theme.slug.clone()),
        base_theme: None,
    }
}

/// Why a theme is not applied, in words.
pub(super) fn theme_failure(failure: &link::LinkError) -> String {
    match failure {
        link::LinkError::NoDesktop => tg_lang::tr::lng_theme_no_desktop(),
        link::LinkError::Invalid => tg_lang::tr::lng_theme_preview_invalid(),
        link::LinkError::Request(raw) => user_error::toast_error("themes", raw),
    }
}

impl ThemesStudio {
    /// The name of the list that is here, for the server to compare.
    pub(super) fn list_hash(&self, part: Part) -> i64 {
        match part {
            Part::Themes => self.cloud_themes_hash,
            Part::ChatThemes => self.chat_theme_picker.cloud_hash(),
            Part::Wallpapers => self.cloud_wallpapers_hash,
            Part::GiftThemes => self.chat_theme_picker.gift_hash(),
            Part::Backdrops => i64::from(self.share_theme_picker.backdrops_hash()),
            Part::PeerColors => i64::from(self.share_theme_picker.peer_colors_hash()),
            Part::ProfileColors => i64::from(self.share_theme_picker.peer_profile_colors_hash()),
        }
    }

    /// Shows a list that came.
    pub(super) fn put_list(&mut self, listed: Listed) {
        let part = match listed {
            Listed::Themes(answer) => {
                if let CloudThemesResult::Themes { hash, themes } = answer {
                    self.cloud_themes_hash = hash;
                    self.set_cloud_themes(themes);
                }
                Part::Themes
            }
            Listed::ChatThemes(answer) => {
                self.chat_theme_picker.put_chat_themes(answer);
                Part::ChatThemes
            }
            Listed::Wallpapers(answer) => {
                if let CloudWallPapersResult::WallPapers { hash, wallpapers } = answer {
                    self.cloud_wallpapers_hash = hash;
                    self.bg_picker.merge_cloud_wallpapers(&wallpapers);
                }
                // Also of a list that is still the same: a file may have failed before.
                self.wanted_patterns = self.bg_picker.missing_patterns();
                Part::Wallpapers
            }
            Listed::GiftThemes(answer) => {
                self.chat_theme_picker.put_gift_themes(answer, false);
                Part::GiftThemes
            }
            Listed::Backdrops(answer) => {
                self.share_theme_picker.put_backdrops(answer);
                Part::Backdrops
            }
            Listed::PeerColors(answer) => {
                self.share_theme_picker.put_peer_colors(answer);
                Part::PeerColors
            }
            Listed::ProfileColors(answer) => {
                self.share_theme_picker.put_profile_colors(answer);
                Part::ProfileColors
            }
        };
        self.work.listed(part, true);
    }

    /// A thread of the studio ended without an answer.
    pub(super) fn lost(&mut self, task: Task) {
        match task {
            Task::CloudSave => self.editor.cloud_save.saving = None,
            Task::ShareTheme => self.share_theme_picker.saving = None,
            Task::Background | Task::ChatTheme => self.saving_looks = SavingLooks::default(),
            _ => {}
        }
    }

    /// The look of a chat in the studio.
    pub(super) fn look(&self, peer_id: i64) -> Look {
        (
            self.chat_background.peer_override(peer_id).cloned(),
            self.chat_theme_picker.applied_choice(peer_id).cloned(),
        )
    }

    fn set_look(&mut self, peer_id: i64, side: Side, (wallpaper, theme): Look) {
        match (side, wallpaper) {
            (Side::Theme, _) => self.chat_theme_picker.set_applied(peer_id, theme),
            (Side::Wallpaper, Some(config)) => self.chat_background.set_peer(peer_id, config),
            (Side::Wallpaper, None) => {
                self.chat_background.clear_peer(peer_id);
            }
        }
        self.preview_cache.invalidate("custom_live");
    }

    /// The look `sent` of a chat was saved, or not.
    fn look_answered(
        &mut self,
        change: LookChange,
        sent: &Look,
        result: Result<(), String>,
        done: String,
    ) -> Option<Note> {
        let back = self
            .saving_looks
            .end(change, result.is_ok().then_some(sent));
        for (side, look) in back {
            self.set_look(change.peer_id, side, look);
        }
        match result {
            Ok(()) => Note::done(done),
            Err(raw) => Note::failure(&raw),
        }
    }

    pub(super) fn background_request(&self, scope: BackgroundApplyScope) -> BackgroundRequest {
        let preview = &self.bg_picker.preview;
        let record = preview.to_cloud_record();
        let is_new = record.document.is_none()
            && !record.is_no_file
            && record.wallpaper.id == tg_theme::CUSTOM_BACKGROUND_ID;
        BackgroundRequest {
            photo: preview.config.custom_image.clone().filter(|_| is_new),
            record,
            scope,
        }
    }

    /// A photo is at the server now: another click does not send it again.
    pub(super) fn keep_uploaded(
        &mut self,
        request: &BackgroundRequest,
        uploaded: Option<CloudWallPaperRecord>,
    ) {
        let preview = &mut self.bg_picker.preview;
        let is_shown = match (&request.photo, &preview.config.custom_image) {
            (Some(sent), Some(shown)) => Arc::ptr_eq(sent, shown),
            _ => false,
        };
        if uploaded.is_some() && is_shown {
            preview.cloud_record = uploaded;
        }
    }

    /// Saves the wallpaper that was applied; `before` is the look the chat had.
    pub(super) fn start_background(
        &mut self,
        ctx: &Context,
        scope: BackgroundApplyScope,
        before: Look,
        done: String,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let request = self.background_request(scope);
        let change = match scope {
            BackgroundApplyScope::AllChats => None,
            BackgroundApplyScope::SingleChat { peer_id, .. } => {
                let sides = &[Side::Wallpaper];
                let change = self.saving_looks.begin(peer_id, sides, &before);
                Some((change, self.look(peer_id)))
            }
        };
        self.work.start(
            ctx,
            &backend,
            (Queue::Saves, Task::Background),
            move |backend| {
                let answer = request.send(backend);
                (request, answer)
            },
            move |studio, (request, (uploaded, result))| {
                studio.keep_uploaded(&request, uploaded);
                match (change, result) {
                    (Some((change, sent)), result) => {
                        studio.look_answered(change, &sent, result, done)
                    }
                    // The wallpaper of all chats is kept on this computer.
                    (None, Ok(())) => Note::done(done),
                    (None, Err(raw)) => Note::failure(&raw),
                }
            },
        );
    }

    /// Takes the wallpaper of a chat back to the common one.
    pub(super) fn start_wallpaper_reset(
        &mut self,
        ctx: &Context,
        peer_id: i64,
        before: Look,
        done: String,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let sides = &[Side::Wallpaper];
        let change = self.saving_looks.begin(peer_id, sides, &before);
        let sent = self.look(peer_id);
        self.work.start(
            ctx,
            &backend,
            (Queue::Saves, Task::Background),
            // `BackgroundBox::resetForPeer`: no wallpaper. "Revert" is for one that the other
            // person set for both.
            move |backend| backend.set_chat_wallpaper(peer_id, None, false, false, None),
            move |studio, result| studio.look_answered(change, &sent, result, done),
        );
    }

    /// Saves the theme of a chat that was applied.
    pub(super) fn start_chat_theme(
        &mut self,
        ctx: &Context,
        (peer_id, choice): (i64, ChatThemeChoice),
        before: Look,
        done: String,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let change = self.saving_looks.begin(peer_id, THEME_SIDES, &before);
        let sent = self.look(peer_id);
        self.work.start(
            ctx,
            &backend,
            (Queue::Saves, Task::ChatTheme),
            move |backend| backend.set_chat_theme(peer_id, &choice),
            move |studio, result| studio.look_answered(change, &sent, result, done),
        );
    }

    /// Adds the previewed wallpaper to those of the account.
    pub(super) fn start_wallpaper_save(&mut self, ctx: &Context) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        if self.work.is_busy(Task::SaveWallpaper) {
            return;
        }
        let request = self.background_request(BackgroundApplyScope::AllChats);
        self.work.start(
            ctx,
            &backend,
            (Queue::Saves, Task::SaveWallpaper),
            move |backend| {
                let answer = request.keep(backend);
                (request, answer)
            },
            |studio, (request, (uploaded, result))| {
                studio.keep_uploaded(&request, uploaded);
                match result {
                    Ok(()) => Note::done("Saved wallpaper to cloud"),
                    Err(raw) => Note::failure(&raw),
                }
            },
        );
    }

    /// Takes a wallpaper that left the gallery out of those of the account.
    pub(super) fn start_wallpaper_removal(&mut self, ctx: &Context, record: CloudWallPaperRecord) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.work.changed(Part::Wallpapers);
        self.work.start(
            ctx,
            &backend,
            (Queue::Saves, Task::RemoveWallpaper),
            move |backend| {
                let result = backend.save_wallpaper(&record, true);
                (record, result)
            },
            |studio, (record, result)| {
                studio.work.changed(Part::Wallpapers);
                let raw = result.err()?;
                studio.bg_picker.merge_cloud_wallpapers(&[record]);
                studio.wanted_patterns = studio.bg_picker.missing_patterns();
                Note::failure(&raw)
            },
        );
    }

    /// Saves the theme of the card with the QR code; the button turns meanwhile.
    pub(super) fn start_share_theme(
        &mut self,
        ctx: &Context,
        peer_id: i64,
        choice: ShareThemeChoice,
        done: String,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.work.start(
            ctx,
            &backend,
            (Queue::Saves, Task::ShareTheme),
            move |backend| {
                let result = backend.set_share_theme(peer_id, &choice);
                (choice, result)
            },
            move |studio, (choice, result)| {
                let is_saved = result.is_ok();
                studio.share_theme_picker.saved(peer_id, &choice, is_saved);
                match result {
                    Ok(()) => Note::done(done),
                    Err(raw) => {
                        let text = user_error::share_theme_or_qr("messages.setShareTheme", &raw);
                        Some(Note {
                            text: text
                                .into_text()
                                .unwrap_or_else(|| user_error::toast_error("themes", &raw)),
                            is_failure: true,
                        })
                    }
                }
            },
        );
    }

    /// The next page of the themes of gifts.
    pub(super) fn start_more_gift_themes(&mut self, ctx: &Context) {
        let Some((backend, offset)) = self
            .backend
            .clone()
            .zip(self.chat_theme_picker.gift_next_offset().map(str::to_owned))
        else {
            return;
        };
        if self.work.is_busy(Task::MoreGiftThemes) {
            return;
        }
        self.work.start(
            ctx,
            &backend,
            (Queue::Now, Task::MoreGiftThemes),
            move |backend| {
                let answer =
                    backend.get_unique_gift_chat_themes(&offset, UNIQUE_GIFT_THEMES_PAGE_LIMIT, 0);
                (offset, answer)
            },
            |studio, (offset, answer)| match answer {
                Ok(answer) => {
                    // The list may have been read from its start meanwhile.
                    let picker = &mut studio.chat_theme_picker;
                    if picker.gift_next_offset() == Some(offset.as_str()) {
                        picker.put_gift_themes(answer, true);
                    }
                    None
                }
                Err(raw) => Note::failure(&raw),
            },
        );
    }

    /// Applies a built-in theme and tells the account.
    pub(super) fn start_embedded_theme(&mut self, ctx: &Context, kind: EmbeddedType) {
        self.put_embedded_theme(kind);
        self.tell_theme(ctx, install_embedded_request(kind));
    }

    /// Tells the account which theme is used. The theme is used here whatever the answer is.
    fn tell_theme(&mut self, ctx: &Context, request: CloudThemeInstallRequest) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.work.start(
            ctx,
            &backend,
            (Queue::Saves, Task::TellTheme),
            move |backend| backend.install_theme(&request),
            |_, result| {
                if let Err(raw) = result {
                    tracing::warn!(error = %raw, "account.installTheme failed");
                }
                None
            },
        );
    }

    /// Loads a cloud theme and applies it, unless another one was chosen or the theme was edited
    /// meanwhile. With `edit` its editor opens then.
    pub(super) fn start_cloud_theme(
        &mut self,
        ctx: &Context,
        record: CloudThemeRecord,
        edit: bool,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let id = record.theme.id;
        if self.work.is_busy(Task::Theme(id)) {
            return;
        }
        self.work.forget(|task| matches!(task, Task::Theme(_)));
        let dark = self.theme_manager.is_dark();
        let generation = self.theme_manager.generation();
        self.work.start(
            ctx,
            &backend,
            (Queue::Now, Task::Theme(id)),
            move |backend| {
                let answer = link::load_cloud_theme(backend, &record, dark)
                    .map_err(|failure| theme_failure(&failure));
                (record, answer)
            },
            {
                let ctx = ctx.clone();
                move |studio, (record, answer)| {
                    if studio.theme_manager.generation() != generation {
                        return None;
                    }
                    let applied = Result::and_then(answer, |loaded| {
                        studio
                            .put_cloud_theme(&record, loaded)
                            .map_err(|_| tg_lang::tr::lng_theme_preview_invalid())
                    });
                    if let Err(text) = applied {
                        return Some(Note {
                            text,
                            is_failure: true,
                        });
                    }
                    studio.tell_theme(&ctx, install_request(&record, dark));
                    if edit {
                        studio
                            .editor
                            .open_cloud_save_dialog(&studio.theme_manager, id);
                        studio.active_tab = ThemesTab::Editor;
                        Note::done(format!("Editing cloud theme '{}'", record.theme.title))
                    } else {
                        Note::done(format!("Installed cloud theme '{}'", record.theme.title))
                    }
                }
            },
        );
    }

    /// The studio and the window show a cloud theme.
    pub(super) fn put_cloud_theme(
        &mut self,
        record: &CloudThemeRecord,
        loaded: LoadedTheme,
    ) -> Result<(), String> {
        self.editor
            .import_from_bytes(
                &loaded.saved.object.content,
                &mut self.theme_manager,
                &mut self.chat_background,
            )
            .map_err(|failure| failure.to_string())?;
        self.app_theme = Some(if record.document.is_some() {
            StudioThemeChange::Test(Box::new(loaded))
        } else {
            StudioThemeChange::Keep(Box::new(loaded))
        });
        // The editor has another theme now: what is still being published is not this one, and does
        // not come back over it.
        self.editor.cloud_save.saving = None;
        self.editor.cloud_save.open = false;
        let _ = self.editor.take_imported();
        self.editor.set_cloud(record.theme.clone());
        self.preview_cache.invalidate("custom_live");
        Ok(())
    }

    /// Adds a cloud theme to those of the account, or takes it out; the button waits meanwhile.
    pub(super) fn start_keep_theme(
        &mut self,
        ctx: &Context,
        record: &CloudThemeRecord,
        unsave: bool,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let (id, access_hash) = (record.theme.id, record.theme.access_hash);
        if self.work.is_busy(Task::KeepTheme(id)) {
            return;
        }
        let title = record.theme.title.clone();
        self.work.start(
            ctx,
            &backend,
            (Queue::Saves, Task::KeepTheme(id)),
            move |backend| backend.save_theme(id, access_hash, unsave),
            move |studio, result| match result {
                Ok(()) => {
                    studio.work.changed(Part::Themes);
                    studio.keep_theme(id, unsave);
                    Note::done(if unsave {
                        format!("Removed cloud theme '{title}'")
                    } else {
                        format!("Saved cloud theme '{title}'")
                    })
                }
                Err(raw) => Note::failure(&raw),
            },
        );
    }

    pub(super) fn keep_theme(&mut self, theme_id: u64, unsave: bool) {
        if unsave {
            self.saved_cloud_theme_ids.remove(&theme_id);
        } else {
            self.saved_cloud_theme_ids.insert(theme_id);
        }
    }

    /// Publishes the edited theme. The box stays open and is locked until the server answered.
    pub(super) fn start_cloud_save(&mut self, ctx: &Context) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        if self.work.is_busy(Task::CloudSave) {
            return;
        }
        // The box says why it cannot be sent.
        let Ok(save) = self
            .editor
            .cloud_save_request(&self.theme_manager, &mut self.chat_background)
        else {
            return;
        };
        let number = self.next_save;
        self.next_save += 1;
        self.editor.cloud_save.saving = Some(number);
        self.work.start(
            ctx,
            &backend,
            (Queue::Saves, Task::CloudSave),
            move |backend| {
                let result = save.send(backend);
                (save, result)
            },
            move |studio, (save, result)| {
                // Another theme may be in the editor by now.
                let is_edited = studio.editor.cloud_save.saving == Some(number);
                let was_open = is_edited && studio.editor.cloud_save.open;
                match result {
                    Ok(saved) => {
                        if is_edited {
                            studio.editor.cloud_saved(&save, &saved);
                        }
                        studio.work.changed(Part::Themes);
                        studio.put_own_theme(&saved);
                        Note::done(format!(
                            "Saved cloud theme '{}' (t.me/addtheme/{})",
                            saved.theme.title, saved.theme.slug
                        ))
                    }
                    Err(raw) => {
                        if is_edited {
                            studio.editor.cloud_not_saved(&raw);
                        }
                        let text = user_error::save_cloud_theme(&raw).into_text();
                        let text = text.or_else(|| {
                            (!was_open).then(|| user_error::toast_error("themes", &raw))
                        })?;
                        Some(Note {
                            text,
                            is_failure: true,
                        })
                    }
                }
            },
        );
    }

    /// A theme of this person is new or has changed.
    pub(super) fn put_own_theme(&mut self, saved: &CloudThemeRecord) {
        let mut themes = self.cloud_themes.iter_mut();
        if let Some(slot) = themes.find(|record| record.theme.id == saved.theme.id) {
            *slot = saved.clone();
        } else {
            self.cloud_themes.insert(0, saved.clone());
        }
    }

    /// Looks up the wallpaper of a link; `put` shows it, unless another one was chosen meanwhile.
    pub(super) fn start_background_link(
        &mut self,
        ctx: &Context,
        slug: &str,
        put: impl FnOnce(&mut Self, CloudWallPaperRecord) + Send + 'static,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.work.forget(|task| task == Task::BackgroundLink);
        let changes = self.bg_picker.preview.changes;
        let lookup = WallPaperLookup::Slug(slug.to_owned());
        self.work.start(
            ctx,
            &backend,
            (Queue::Now, Task::BackgroundLink),
            move |backend| backend.get_multi_wallpapers(&[lookup]),
            move |studio, answer| {
                let list = match answer {
                    Ok(list) => list,
                    Err(raw) => return Note::failure(&raw),
                };
                studio.bg_picker.merge_cloud_wallpapers(&list);
                let Some(first) = list.into_iter().next() else {
                    return Some(Note {
                        text: tg_lang::tr::lng_background_bad_link(),
                        is_failure: true,
                    });
                };
                if studio.bg_picker.preview.changes == changes {
                    put(studio, first);
                }
                None
            },
        );
    }
}
