//! Fullscreen media viewer overlay for photos, videos, GIFs, and documents.
//!
//! Port origin: `Telegram/SourceFiles/media/view/media_view_overlay_widget.h` and
//! `Telegram/SourceFiles/media/view/media_view_overlay_widget.cpp`.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align2, Area, Color32, ColorImage, CornerRadius, CursorIcon, FontFamily, FontId, Id, Key,
    Order, Pos2, Rect, Role, Sense, Stroke, TextureHandle, TextureOptions, Ui, Vec2,
    ViewportCommand, WidgetInfo,
};
use image::DynamicImage;
use tg_app_core::chat_helpers::backend::AttachedStickersMedia;
use tg_app_core::info::backend::SharedMediaTab;
use tg_app_core::media::transfers::{FileTarget, FinishedTransfer, TransferError, TransferKind};
use tg_text::{EntityType, TextWithEntities, utf16_range_to_utf8};
use tg_ui::fonts::{ensure_tdesktop_fonts, font_id_from_style};
use tg_ui::tg_style::st;
use tg_video::{FramePopOutcome, PlayerStage};

use crate::media::video_playback::{
    ViewerPlayer, drop_unplayed_audio, frame_color_image, next_step_delay,
};
use crate::media::video_sound::VideoSoundOutput;

use crate::media::backend::{MediaBackend, MediaItem, MediaItemId, MediaItemKind, MediaRef};
use crate::media::controls::{PlaybackControlsAction, PlaybackControlsState, TimestampChapter};
use crate::media::disappearing::{DisappearingEvent, ShownDisappearing};
use crate::media::group_thumbs::{GroupThumbsStrip, album_strip_range};
use crate::media::ocr_selection::{
    OcrOverlayState, OcrSelection, image_rect_to_screen, recognized_text_in_reading_order,
};
use crate::media::pip::{PipRect, PipResumeState, PipWindow};
use crate::media::strings;
use crate::media::style::{
    MEDIAVIEW_BG, MEDIAVIEW_CAPTION_BG, MEDIAVIEW_CAPTION_FG, MEDIAVIEW_CAPTION_PAD_X,
    MEDIAVIEW_CAPTION_PAD_Y, MEDIAVIEW_CAPTION_RADIUS, MEDIAVIEW_CONTROL_BG, MEDIAVIEW_CONTROL_FG,
    MEDIAVIEW_CONTROLLER_HEIGHT, MEDIAVIEW_HIDE_DURATION_MS, MEDIAVIEW_MENU_BG,
    MEDIAVIEW_MENU_BG_OVER, MEDIAVIEW_MENU_DANGER_FG, MEDIAVIEW_MENU_FG, MEDIAVIEW_SAVE_MSG_BG,
    MEDIAVIEW_SAVE_MSG_FG, MEDIAVIEW_SAVE_MSG_SHOWN_MS, MEDIAVIEW_SHOW_DURATION_MS,
    MEDIAVIEW_TEXT_LINK_FG, MEDIAVIEW_VIDEO_BG, MEDIAVIEW_WAIT_HIDE_MS, MediaColors,
    paint_centered_style_icon, paint_centered_style_icon_alpha, paint_transparent_checkerboard,
    with_opacity,
};
use crate::media::video_stream::{
    PlaybackSponsoredEvent, PlaybackSponsoredOverlay, SponsoredForVideo, ThemeFilePreview,
    ThemePreviewAction, VideoStreamAction, VideoStreamDescriptor, VideoStreamViewer,
};
use crate::media::viewer_loading::{
    LoadedContent, ThumbLoader, VideoStart, read_content, start_reading, transformed,
};
use crate::media::zoom::ZoomState;
use tg_platform::ocr::{OcrResult, recognize_rgba8};
use tg_platform::screenshot_protection::{ReasonId, ScreenshotProtectionManager};

/// `OverlayWidget::_minUsedTop` (`topNotchSkip()`): zero on desktop, the content may use the
/// whole screen height.
const MIN_USED_TOP: f64 = 0.0;

/// `kMaximizedIconOpacity`: idle opacity of the viewer's icons and footer text while it covers
/// the screen (`OverlayWidget::controlOpacity`).
const MAXIMIZED_ICON_OPACITY: f32 = 0.6;

/// Standard arrow-key seek step in fullscreen video mode (`kSeekTimeMs = 5s`).
pub const SEEK_STEP_SHORT_MS: i64 = 5_000;
/// Long `J`/`L` keyboard seek step (`kSeekTimeMsLong = 10s`).
pub const SEEK_STEP_LONG_MS: i64 = 10_000;

/// Ordered gallery sibling navigator (`_sharedMediaData` / `moveToNext`).
#[derive(Debug, Clone, Default)]
pub struct GalleryNavigator {
    items: Vec<MediaItem>,
    current_index: usize,
}

impl GalleryNavigator {
    /// Creates a navigator from sibling `items`, focusing `target_id` if present.
    #[must_use]
    pub fn new(items: Vec<MediaItem>, target_id: MediaItemId) -> Self {
        let current_index = items
            .iter()
            .position(|item| item.id == target_id)
            .unwrap_or(0);
        Self {
            items,
            current_index,
        }
    }

    /// Moves to the item of message `msg_id` of chat `peer_id` when it shows the same media: the
    /// gallery may have it more than once, also in both parts of a supergroup.
    fn focus_message(&mut self, peer_id: i64, msg_id: i32) {
        let Some(id) = self.current().map(|item| item.id) else {
            return;
        };
        if let Some(index) = self
            .items
            .iter()
            .position(|item| item.id == id && item.msg_id == msg_id && item.peer_id == peer_id)
        {
            self.current_index = index;
        }
    }

    /// Returns `true` when there are no items in the gallery.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Returns total number of gallery items.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Returns all sibling items in gallery order.
    #[must_use]
    pub fn items(&self) -> &[MediaItem] {
        &self.items
    }

    /// Jumps directly to `index` if in bounds. Returns `true` if index changed.
    pub fn jump_to(&mut self, index: usize) -> bool {
        if index < self.items.len() && index != self.current_index {
            self.current_index = index;
            true
        } else {
            false
        }
    }

    /// Returns the 0-based active index.
    #[must_use]
    pub const fn current_index(&self) -> usize {
        self.current_index
    }

    /// Returns the currently displayed [`MediaItem`], if any.
    #[must_use]
    pub fn current(&self) -> Option<&MediaItem> {
        self.items.get(self.current_index)
    }

    /// Returns `true` when navigating backward (`delta = -1`) is possible.
    #[must_use]
    pub fn can_prev(&self) -> bool {
        self.current_index > 0
    }

    /// Returns `true` when navigating forward (`delta = +1`) is possible.
    #[must_use]
    pub fn can_next(&self) -> bool {
        self.current_index + 1 < self.items.len()
    }

    /// Moves by `delta` (`-1` for previous, `+1` for next). Returns `true` if index changed.
    pub fn move_by(&mut self, delta: i32) -> bool {
        if self.items.is_empty() || delta == 0 {
            return false;
        }
        let target = self.current_index as isize + delta as isize;
        if target < 0 || (target as usize) >= self.items.len() {
            return false;
        }
        self.current_index = target as usize;
        true
    }

    /// Removes the current item (e.g. after Delete) and keeps index valid.
    pub fn remove_current(&mut self) -> Option<MediaItem> {
        if self.items.is_empty() {
            return None;
        }
        let removed = self.items.remove(self.current_index);
        if self.current_index >= self.items.len() && !self.items.is_empty() {
            self.current_index = self.items.len() - 1;
        }
        Some(removed)
    }

    /// Returns localized gallery counter text (`lng_mediaview_n_of_amount` /
    /// `lng_mediaview_file_n_of_amount`) when multiple siblings exist.
    #[must_use]
    pub fn counter_text(&self) -> Option<String> {
        if self.items.len() <= 1 {
            return None;
        }
        let n = (self.current_index + 1).to_string();
        let amount = self.items.len().to_string();
        match self.current().map(|i| i.kind) {
            Some(MediaItemKind::Photo) | None => {
                Some(tg_lang::tr::lng_mediaview_n_of_amount(&n, &amount))
            }
            Some(_) => {
                let file = self
                    .current()
                    .map(|i| i.file_name.clone())
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(tg_lang::tr::lng_mediaview_doc_image);
                Some(tg_lang::tr::lng_mediaview_file_n_of_amount(
                    &file, &n, &amount,
                ))
            }
        }
    }
}

/// `Storage::SharedMediaType` the viewer navigates for an item (`OverlayWidget::sharedMediaType`):
/// photos and videos share one list, GIFs, round videos, live streams and files each have their
/// own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SharedMediaKind {
    PhotoVideo,
    Gif,
    RoundVoice,
    Stream,
    File,
}

const fn shared_media_kind(kind: MediaItemKind) -> SharedMediaKind {
    match kind {
        MediaItemKind::Photo | MediaItemKind::Video => SharedMediaKind::PhotoVideo,
        MediaItemKind::Gif => SharedMediaKind::Gif,
        MediaItemKind::RoundVideo => SharedMediaKind::RoundVoice,
        MediaItemKind::VideoStream => SharedMediaKind::Stream,
        MediaItemKind::Theme | MediaItemKind::Document => SharedMediaKind::File,
    }
}

/// Keeps only the siblings in the same shared-media list as `target_id` (a `.txt` file is never
/// part of a photo's "Photo N of M"). Unknown targets keep the list as given.
#[must_use]
pub fn filter_gallery_siblings(items: Vec<MediaItem>, target_id: MediaItemId) -> Vec<MediaItem> {
    let Some(kind) = items
        .iter()
        .find(|item| item.id == target_id)
        .map(|item| shared_media_kind(item.kind))
    else {
        return items;
    };
    items
        .into_iter()
        .filter(|item| shared_media_kind(item.kind) == kind)
        .collect()
}

/// So long the picture before stays while the next one is read; then «Loading…» says why nothing comes.
const HELD_PICTURE_MS: i64 = 300;
/// How often a frame looks for what another thread has read.
const LOADING_REPAINT: std::time::Duration = std::time::Duration::from_millis(16);

/// Opacity of the viewer's over-controls (header, arrows, caption, thumbnails, bottom bar):
/// tdesktop's `_controlsOpacity`, shown on activity and hidden `mediaviewWaitHide` ms later over
/// `mediaviewHideDuration` (`OverlayWidget::activateControls` / `hideControls`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlsFade {
    last_activity_ms: i64,
    opacity: f32,
    last_step_ms: i64,
}

impl Default for ControlsFade {
    fn default() -> Self {
        Self {
            last_activity_ms: 0,
            opacity: 1.0,
            last_step_ms: 0,
        }
    }
}

impl ControlsFade {
    /// Shows the controls and restarts the hide timer (`activateControls`).
    pub const fn activate(&mut self, now_ms: i64) {
        self.last_activity_ms = now_ms;
    }

    /// Advances the fade to `now_ms`; `hold` keeps the controls shown (menu open, mouse pressed).
    pub fn step(&mut self, now_ms: i64, hold: bool) -> f32 {
        let dt = (now_ms - self.last_step_ms).max(0) as f32;
        self.last_step_ms = now_ms;
        if hold {
            self.last_activity_ms = now_ms;
        }
        let idle_ms = (now_ms - self.last_activity_ms).max(0) as u64;
        if idle_ms <= MEDIAVIEW_WAIT_HIDE_MS {
            let step = dt / MEDIAVIEW_SHOW_DURATION_MS.max(1) as f32;
            self.opacity = (self.opacity + step).min(1.0);
        } else {
            let fade_elapsed = (idle_ms - MEDIAVIEW_WAIT_HIDE_MS) as f32;
            let target = 1.0 - (fade_elapsed / MEDIAVIEW_HIDE_DURATION_MS.max(1) as f32);
            self.opacity = self.opacity.min(target.clamp(0.0, 1.0));
        }
        self.opacity
    }

    /// Current opacity in `[0, 1]`.
    #[must_use]
    pub const fn opacity(&self) -> f32 {
        self.opacity
    }

    /// Returns `true` while the fade still changes and needs repaints.
    #[must_use]
    pub fn is_animating(&self, now_ms: i64) -> bool {
        let idle_ms = (now_ms - self.last_activity_ms).max(0) as u64;
        (self.opacity > 0.0 && idle_ms <= MEDIAVIEW_WAIT_HIDE_MS + MEDIAVIEW_HIDE_DURATION_MS)
            || (idle_ms <= MEDIAVIEW_WAIT_HIDE_MS && self.opacity < 1.0)
    }
}

/// `mediaview/shadow_top` and the height of `mediaview/shadow_bottom`, at 100 %.
const SHADOW_TOP: Vec2 = Vec2::new(150.0, 40.0);
const SHADOW_BOTTOM: f32 = 70.0;
/// `st::mediaviewSpeedBoostHoldDelay`.
const SPEED_HOLD_MS: i64 = 200;
/// `kSpeedBoost`.
const SPEED_BOOST: f64 = 2.0;
const DIGITS: [Key; 10] = [
    Key::Num0,
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
];

/// Action events emitted by [`MediaOverlayWidget::show`] to the host window.
#[derive(Debug)]
pub enum OverlayEvent {
    /// User closed the viewer (`Esc`, close button, or backdrop click).
    Closed,
    /// The title was clicked, or "View all photos" / "View all files" in the menu: the page of
    /// the profile with these media (`OverlayWidget::showMediaOverview`).
    ShowOverview {
        /// Chat of the media on show.
        peer_id: i64,
        /// The page.
        tab: SharedMediaTab,
    },
    /// The name of the sender was clicked: this person's profile.
    OpenSender(i64),
    /// User clicked "Show in Chat".
    ShowInChat {
        /// Chat peer ID.
        peer_id: i64,
        /// Message ID.
        msg_id: i32,
    },
    /// User clicked "Forward".
    Forward(MediaRef),
    /// User chose "Delete": the viewer closed, the window asks with the normal delete box.
    Delete(MediaRef),
    /// "Save" with "Ask download path for each file": the window asks where.
    SaveAs {
        /// The message and its media.
        item: MediaRef,
        /// Suggested file name.
        file_name: String,
    },
    /// Media was saved to `path`.
    Saved(PathBuf),
    /// Media or current video frame was copied.
    Copied(MediaItemId),
    /// User requested opening media in external application.
    OpenExternal(PathBuf),
    /// Opening an executable, unknown-extension, extensionless, or IP-revealing item requires
    /// explicit user confirmation (`Data::LaunchWithWarning`).
    ConfirmOpenExternal {
        /// Target media item.
        item: MediaRef,
        /// Sanitized display filename.
        file_name: String,
    },
    /// User switched the active video into Picture-in-Picture mode.
    EnterPip(Box<PipWindow>),
    /// A link in the caption was clicked.
    OpenLink {
        /// The address, or a `tg_ui::entity_link` target (hashtag, command, name).
        target: String,
        /// The text does not show the address: ask before opening it.
        hidden: bool,
    },
    /// Event emitted by the live RTMP/HLS video stream viewer (`media_view_video_stream`).
    VideoStream(VideoStreamAction),
    /// Event emitted by the video-viewer sponsored message overlay (`media_view_playback_sponsored`).
    Sponsored(PlaybackSponsoredEvent),
    /// User clicked "Apply Theme" inside the `.tdesktop-theme`/`.tdesktop-palette` preview card.
    ApplyThemePreview {
        /// Media item ID.
        item_id: MediaItemId,
        /// Theme display name.
        theme_name: String,
        /// Original raw theme file bytes.
        raw_bytes: Vec<u8>,
    },
    /// User clicked "Attached Stickers" (`tr::lng_context_attached_stickers`) for a photo/video
    /// that carries attached stickers or masks (`OverlayWidget::showAttachedStickers`).
    AttachedStickers {
        /// Real photo or document reference to pass to `messages.getAttachedStickers`.
        media: AttachedStickersMedia,
        /// Display label describing the inspected media.
        media_label: String,
    },
}

/// Active decoded content state held by [`MediaOverlayWidget`].
enum ActiveContent {
    None,
    /// The file is read and decoded on another thread.
    Loading(mpsc::Receiver<LoadedContent>),
    Photo {
        base_image: DynamicImage,
        texture: Option<TextureHandle>,
        rendered_rotation: i32,
        rendered_flip_h: bool,
        rendered_flip_v: bool,
        has_alpha: bool,
    },
    Video {
        player: Box<ViewerPlayer>,
        texture: Option<TextureHandle>,
        rendered_rotation: i32,
        rendered_flip_h: bool,
        rendered_flip_v: bool,
    },
    VideoStream(Box<VideoStreamViewer>),
    ThemePreview(Box<ThemeFilePreview>),
    Error(String),
}

struct ToastBanner {
    text: String,
    shown_at_ms: i64,
}

/// Fullscreen media viewer overlay (`Media::View::OverlayWidget`).
pub struct MediaOverlayWidget {
    open: bool,
    gallery: GalleryNavigator,
    zoom: ZoomState,
    controls: PlaybackControlsState,
    content: ActiveContent,
    /// The picture before, its place and since when it waits: it stays until the next one is read.
    held: Option<(TextureHandle, Rect, i64)>,
    /// Where the picture was painted last.
    photo_rect: Rect,
    more_menu_open: bool,
    caption_expanded: bool,
    revealed_spoilers: HashSet<usize>,
    toast: Option<ToastBanner>,
    last_viewport_size: Vec2,
    last_world_ms: i64,
    save_directory: PathBuf,
    /// Settings > "Ask download path for each file".
    ask_save_path: bool,
    volume: f64,
    speed: f64,
    ocr: OcrOverlayState,
    group_thumbs: GroupThumbsStrip,
    /// Where the caption was drawn last.
    #[cfg(test)]
    caption_drawn: Option<(Rect, Arc<egui::Galley>)>,
    thumb_loader: ThumbLoader,
    /// The message on show was found in its chat when it was opened.
    message_known: bool,
    /// A picture is on its way to the clipboard.
    copying: Option<mpsc::Receiver<Result<MediaItemId, String>>>,
    screenshot_protection: ScreenshotProtectionManager,
    protection_reason: Option<ReasonId>,
    playback_sponsored: PlaybackSponsoredOverlay,
    controls_fade: ControlsFade,
    /// Where videos play their sound (TGB-3041); `None` plays them silently.
    video_sound: Option<VideoSoundOutput>,
    in_call: bool,
    /// The video that a call paused: it goes on after the call (`Streamed::resumeOnCallEnd`).
    paused_by_call: Option<MediaRef>,
    /// Mirrors the shared video volume into the saved settings (TGB-3050).
    volume_sync: crate::media::VideoVolumeSync,
    /// The view-once or timed item shown now, if it is one.
    disappearing: Option<ShownDisappearing>,
    disappearing_events: Vec<DisappearingEvent>,
    /// Something besides the viewer shows protected content in the window.
    protected_elsewhere: bool,
    /// The video the marks on the playback line are of, with its length.
    chapters_of: Option<(MediaRef, i64)>,
    /// Where the menu of a right click opened; `None`: over the three dots.
    menu_at: Option<Pos2>,
    /// The space bar is down since then, and the speed before it doubled.
    space_held_since: Option<(i64, Option<f64>)>,
    /// Where the video on show was last asked to start.
    started_at_ms: i64,
    /// A video whose stream failed is opened again at this time with the next frame.
    restart_at_ms: Option<i64>,
}

impl Default for MediaOverlayWidget {
    fn default() -> Self {
        Self::new()
    }
}

/// The name the "Save As" dialog starts with (`FileNameForSave`): the sender chose it, so no
/// folders and no marks that turn its end around.
pub(crate) fn suggested_file_name(file_name: &str) -> String {
    tg_platform::file_safety::sanitize_filename(file_name)
}

/// Asks where to save a file (`FileDialog::GetWritePath`); `None` when the person cancels.
#[must_use]
pub fn choose_save_path(folder: &std::path::Path, file_name: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_directory(folder)
        .set_file_name(suggested_file_name(file_name))
        .save_file()
}

/// Default folder for "Save as" from the media viewer: the user's Downloads folder
/// (`<USERPROFILE>\Downloads\Rustgram` on Windows, `<HOME>/Downloads/Rustgram` elsewhere), like
/// tdesktop's `Core::App().downloadPath()` default. Falls back to a temp folder only when neither
/// home variable is set.
#[must_use]
pub fn default_save_directory() -> PathBuf {
    ["USERPROFILE", "HOME"]
        .into_iter()
        .filter_map(std::env::var_os)
        .find(|v| !v.is_empty())
        .map_or_else(
            || std::env::temp_dir().join("RustgramDownloads"),
            |home| PathBuf::from(home).join("Downloads").join("Rustgram"),
        )
}

impl MediaOverlayWidget {
    /// Creates a closed media overlay widget with default settings.
    #[must_use]
    pub fn new() -> Self {
        Self {
            open: false,
            gallery: GalleryNavigator::default(),
            zoom: ZoomState::default(),
            controls: PlaybackControlsState::default(),
            content: ActiveContent::None,
            held: None,
            photo_rect: Rect::NOTHING,
            more_menu_open: false,
            caption_expanded: false,
            revealed_spoilers: HashSet::new(),
            toast: None,
            last_viewport_size: Vec2::new(1280.0, 800.0),
            last_world_ms: 0,
            save_directory: default_save_directory(),
            ask_save_path: false,
            volume: 1.0,
            speed: 1.0,
            ocr: OcrOverlayState::default(),
            group_thumbs: GroupThumbsStrip::new(),
            #[cfg(test)]
            caption_drawn: None,
            thumb_loader: ThumbLoader::default(),
            message_known: false,
            copying: None,
            screenshot_protection: ScreenshotProtectionManager::new(),
            protection_reason: None,
            playback_sponsored: PlaybackSponsoredOverlay::new(),
            controls_fade: ControlsFade::default(),
            video_sound: None,
            in_call: false,
            paused_by_call: None,
            volume_sync: crate::media::VideoVolumeSync::new(),
            disappearing: None,
            disappearing_events: Vec::new(),
            protected_elsewhere: false,
            chapters_of: None,
            menu_at: None,
            space_held_since: None,
            started_at_ms: 0,
            restart_at_ms: None,
        }
    }

    /// Sets where videos play their sound (the app's mixer and output device). A video that is
    /// already open starts playing its sound through it.
    pub fn set_video_sound_output(&mut self, output: Option<VideoSoundOutput>) {
        let same = match (&self.video_sound, &output) {
            (Some(a), Some(b)) => a.same_as(b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.video_sound = output;
        }
        if let Some(output) = self.video_sound.clone() {
            self.adopt_shared_volume(&output);
        }
        self.attach_video_sound();
    }

    /// The viewer plays at the shared video volume (`Core::Settings::videoVolume`), which
    /// stories or PiP may have changed since.
    fn adopt_shared_volume(&mut self, output: &VideoSoundOutput) {
        let volume = output.volume();
        if (volume - self.volume).abs() > f64::EPSILON {
            self.volume = volume;
            self.controls.set_volume(volume);
        }
    }

    /// Loads the saved video volume (`CoreSettings::video_volume`) into the mixer on the
    /// first call and saves later changes a second after they settle, as tdesktop's
    /// `saveSettingsDelayed`. Call it every frame, whether the viewer is open or not.
    pub fn sync_saved_video_volume(
        &mut self,
        output: &VideoSoundOutput,
        saved: &mut f64,
        now: std::time::Instant,
    ) -> bool {
        let changed = self.volume_sync.sync(output, saved, now);
        // Before the first video opens, so it starts at the saved volume, not the default.
        self.adopt_shared_volume(output);
        changed
    }

    /// Sets the shared video volume from the viewer's controls
    /// (`playbackControlsVolumeChanged`).
    fn set_shared_volume(&mut self, volume: f64) {
        self.volume = volume;
        if let Some(output) = &self.video_sound {
            output.set_volume(volume);
        }
    }

    fn attach_video_sound(&mut self) {
        if let (Some(output), ActiveContent::Video { player, .. }) =
            (&self.video_sound, &mut self.content)
            && player.wants_audio_output()
        {
            player.attach_audio(output.player_audio());
        }
    }

    /// Presentation time of the video frame on screen, if a video is open.
    #[must_use]
    pub fn video_frame_pts_ms(&self) -> Option<i64> {
        match &self.content {
            ActiveContent::Video { player, .. } => {
                player.current_video_frame().map(|frame| frame.pts_ms)
            }
            _ => None,
        }
    }

    /// Opacity of the header, arrows, caption, thumbnails and bottom bar (`_controlsOpacity`).
    #[must_use]
    pub const fn controls_opacity(&self) -> f32 {
        self.controls_fade.opacity()
    }

    /// Returns `true` when the currently displayed media item forbids saving/forwarding
    /// (`OverlayWidget::contentNeedsScreenshotProtection` in `media_view_overlay_widget.cpp:6199`).
    #[must_use]
    pub fn content_needs_screenshot_protection(&self) -> bool {
        self.open
            && self
                .gallery
                .current()
                .is_some_and(|item| !item.allows_save || !item.allows_forward)
    }

    /// Whether the window shows protected content outside the viewer (the view-once voice and
    /// video message layer): [`Self::sync_screenshot_protection`] protects it as well.
    pub fn set_protected_elsewhere(&mut self, protected: bool) {
        self.protected_elsewhere = protected;
    }

    /// What happened to view-once and timed media since the last call.
    pub fn take_disappearing_events(&mut self) -> Vec<DisappearingEvent> {
        std::mem::take(&mut self.disappearing_events)
    }

    /// Synchronizes Windows `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` for `hwnd`
    /// with [`Self::content_needs_screenshot_protection`].
    pub fn sync_screenshot_protection(&mut self, hwnd: isize) {
        let needed = self.protected_elsewhere || self.content_needs_screenshot_protection();
        match self.protection_reason {
            Some(id) => {
                let _ = self.screenshot_protection.set_reason_window(id, hwnd);
                let _ = self.screenshot_protection.set_reason_active(id, needed);
            }
            None if hwnd != 0 && needed => {
                if let Ok(id) = self.screenshot_protection.add_content_reason(hwnd, true) {
                    self.protection_reason = Some(id);
                }
            }
            None => {}
        }
    }

    /// Returns `true` when screenshot protection is currently active on `hwnd`.
    #[must_use]
    pub fn is_screenshot_protected(&self, hwnd: isize) -> bool {
        self.screenshot_protection.is_protected(hwnd)
    }

    /// Returns a shared reference to the current OCR text recognition & selection state.
    #[must_use]
    pub const fn ocr_state(&self) -> &OcrOverlayState {
        &self.ocr
    }

    /// Returns a mutable reference to the current OCR text recognition & selection state.
    pub fn ocr_state_mut(&mut self) -> &mut OcrOverlayState {
        &mut self.ocr
    }

    /// Runs `Windows.Media.Ocr` on the currently displayed photo (if allowed by `allows_save`).
    pub fn recognize_current_photo(&mut self, world_now_ms: i64) -> Option<&OcrResult> {
        let allows_save = self.gallery.current().is_some_and(|i| i.allows_save);
        if !allows_save {
            return None;
        }
        if self.ocr.result.is_some() {
            self.ocr.active = true;
            return self.ocr.result.as_ref();
        }
        let ActiveContent::Photo { base_image, .. } = &self.content else {
            return None;
        };
        let rgba = base_image.to_rgba8();
        match recognize_rgba8(rgba.as_raw(), rgba.width(), rgba.height(), None) {
            Ok(res) if res.has_text() => {
                self.ocr.result = Some(res);
                self.ocr.active = true;
                self.ocr.selection.clear();
                self.ocr.result.as_ref()
            }
            Ok(_) => {
                self.ocr.active = false;
                self.show_toast(strings::OCR_NO_TEXT_FOUND, world_now_ms);
                None
            }
            Err(_) => {
                self.ocr.active = false;
                self.show_toast(strings::OCR_UNAVAILABLE, world_now_ms);
                None
            }
        }
    }

    /// Injects a precomputed [`OcrResult`] and activates OCR text selection (for tests).
    pub fn set_ocr_result_for_test(&mut self, result: OcrResult) {
        self.ocr.result = Some(result);
        self.ocr.active = true;
        self.ocr.selection.clear();
    }

    /// Configures the default directory used by quick Save As actions.
    pub const fn set_ask_save_path(&mut self, ask: bool) {
        self.ask_save_path = ask;
    }

    /// Sets the folder "Save" writes to.
    pub fn set_save_directory(&mut self, dir: PathBuf) {
        self.save_directory = dir;
    }

    /// Directory used by quick Save As actions.
    #[must_use]
    pub fn save_directory(&self) -> &std::path::Path {
        &self.save_directory
    }

    /// Returns `true` when the fullscreen overlay is currently visible.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Returns a shared reference to the current [`ZoomState`].
    #[must_use]
    pub const fn zoom_state(&self) -> &ZoomState {
        &self.zoom
    }

    /// Returns a mutable reference to the current [`ZoomState`].
    pub fn zoom_state_mut(&mut self) -> &mut ZoomState {
        &mut self.zoom
    }

    /// Returns a shared reference to the gallery navigator.
    #[must_use]
    pub const fn gallery(&self) -> &GalleryNavigator {
        &self.gallery
    }

    /// Returns a shared reference to the video playback controls state.
    #[must_use]
    pub const fn controls(&self) -> &PlaybackControlsState {
        &self.controls
    }

    /// Returns a mutable reference to the video playback controls state.
    pub fn controls_mut(&mut self) -> &mut PlaybackControlsState {
        &mut self.controls
    }

    /// The item on screen goes away: view-once media that was shown is used up.
    fn finish_disappearing(&mut self) {
        let finished = self.disappearing.take();
        self.disappearing_events
            .extend(finished.and_then(ShownDisappearing::closed));
    }

    /// Reports the first painted frame of self-destructing media and closes the viewer when its
    /// countdown ends; a video plays to its end first (`_ttlDeferredClose`).
    fn step_disappearing(&mut self, ctx: &egui::Context, world_now_ms: i64) {
        let Some(shown) = self.disappearing.as_mut() else {
            return;
        };
        let (painted, playing) = match &self.content {
            ActiveContent::Photo { texture, .. } => (texture.is_some(), false),
            ActiveContent::Video {
                player, texture, ..
            } => (
                texture.is_some(),
                // A GIF starts again and again: there is no end to wait for.
                !self
                    .gallery
                    .current()
                    .is_some_and(|item| item.kind.loops_by_default())
                    && player.is_active(),
            ),
            _ => (false, false),
        };
        if painted {
            self.disappearing_events
                .extend(shown.first_frame(world_now_ms));
        }
        let Some(left_ms) = shown.left_ms(world_now_ms) else {
            return;
        };
        if left_ms == 0 && !playing {
            self.close();
        } else {
            let next = u64::try_from(left_ms.clamp(50, 1_000)).unwrap_or(1_000);
            ctx.request_repaint_after(std::time::Duration::from_millis(next));
        }
    }

    /// The small pictures go with the viewer; those that did not come are asked for again.
    fn forget_album_pictures(&mut self) {
        self.group_thumbs = GroupThumbsStrip::new();
        self.thumb_loader = ThumbLoader::default();
    }

    /// Closes the overlay and releases active streaming/photo buffers.
    pub fn close(&mut self) {
        self.finish_disappearing();
        self.end_space_boost();
        self.open = false;
        self.content = ActiveContent::None;
        self.held = None;
        self.forget_album_pictures();
        self.more_menu_open = false;
        self.controls.speed_menu_open = false;
        self.ocr.reset();
        self.playback_sponsored = PlaybackSponsoredOverlay::new();
        if let Some(id) = self.protection_reason {
            let _ = self.screenshot_protection.set_reason_active(id, false);
        }
    }

    /// Opens an RTMP/HLS live video stream directly inside the media overlay
    /// (`media_view_video_stream.cpp`).
    pub fn open_video_stream(&mut self, descriptor: VideoStreamDescriptor, world_now_ms: i64) {
        self.finish_disappearing();
        let item = MediaItem {
            id: MediaItemId(descriptor.call_id as u64),
            peer_id: descriptor.peer_id,
            msg_id: descriptor.join_msg_id,
            kind: MediaItemKind::VideoStream,
            width: 1280,
            height: 720,
            duration_ms: 0,
            file_size: 0,
            file_name: descriptor.title.clone(),
            mime_type: "application/x-tg-video-stream".to_owned(),
            sender_name: descriptor.title.clone(),
            date_text: "LIVE".to_owned(),
            caption: TextWithEntities::default(),
            rotation_degrees: 0,
            has_alpha: false,
            allows_forward: false,
            allows_delete: false,
            allows_save: false,
            local_path: None,
            grouped_id: None,
            attached_stickers_media: None,
        };
        self.gallery = GalleryNavigator::new(vec![item], MediaItemId(descriptor.call_id as u64));
        self.message_known = false;
        self.open = true;
        self.more_menu_open = false;
        self.ocr.reset();
        self.playback_sponsored = PlaybackSponsoredOverlay::new();
        self.last_world_ms = world_now_ms;
        self.content =
            ActiveContent::VideoStream(Box::new(VideoStreamViewer::new(descriptor, self.volume)));
    }

    /// Opens a `.tdesktop-theme` / `.tdesktop-palette` file preview directly from raw bytes
    /// (`OverlayWidget::showThemePreview` in `media_view_overlay_widget.cpp`).
    pub fn open_theme_preview_bytes(
        &mut self,
        item_id: MediaItemId,
        file_name: &str,
        bytes: Vec<u8>,
        users_count: u32,
        world_now_ms: i64,
    ) -> Result<(), String> {
        let mut preview = ThemeFilePreview::from_bytes(item_id, file_name, bytes)?;
        preview.users_count = users_count;
        let item = MediaItem {
            id: item_id,
            peer_id: 0,
            msg_id: 0,
            kind: MediaItemKind::Theme,
            width: 640,
            height: 460,
            duration_ms: 0,
            file_size: preview.raw_bytes.len() as u64,
            file_name: file_name.to_owned(),
            mime_type: "application/x-tgtheme-tdesktop".to_owned(),
            sender_name: preview.theme_name.clone(),
            date_text: "Theme Preview".to_owned(),
            caption: TextWithEntities::default(),
            rotation_degrees: 0,
            has_alpha: false,
            allows_forward: true,
            allows_delete: false,
            allows_save: true,
            local_path: None,
            grouped_id: None,
            attached_stickers_media: None,
        };
        self.finish_disappearing();
        self.gallery = GalleryNavigator::new(vec![item], item_id);
        self.message_known = false;
        self.open = true;
        self.more_menu_open = false;
        self.ocr.reset();
        self.playback_sponsored = PlaybackSponsoredOverlay::new();
        self.last_world_ms = world_now_ms;
        self.content = ActiveContent::ThemePreview(Box::new(preview));
        Ok(())
    }

    /// Attaches video-viewer sponsored message data (`media_view_playback_sponsored`) to the
    /// active video playback session and starts its timer immediately when playing.
    pub fn attach_video_sponsored(
        &mut self,
        data: SponsoredForVideo,
        world_now_ms: i64,
    ) -> Vec<PlaybackSponsoredEvent> {
        let mut events = self.playback_sponsored.set_data(data, world_now_ms);
        if matches!(self.content, ActiveContent::Video { .. }) {
            let is_paused = matches!(
                &self.content,
                ActiveContent::Video { player, .. } if player.is_paused()
            );
            events.extend(self.playback_sponsored.set_paused(is_paused, world_now_ms));
            events.extend(self.playback_sponsored.start(world_now_ms));
        }
        events
    }

    /// Returns a reference to the active [`VideoStreamViewer`], if showing a live stream.
    #[must_use]
    pub fn video_stream(&self) -> Option<&VideoStreamViewer> {
        match &self.content {
            ActiveContent::VideoStream(v) => Some(v),
            _ => None,
        }
    }

    /// Returns a mutable reference to the active [`VideoStreamViewer`], if showing a live stream.
    pub fn video_stream_mut(&mut self) -> Option<&mut VideoStreamViewer> {
        match &mut self.content {
            ActiveContent::VideoStream(v) => Some(v),
            _ => None,
        }
    }

    /// Returns a reference to the active [`ThemeFilePreview`], if previewing a theme file.
    #[must_use]
    pub fn theme_preview(&self) -> Option<&ThemeFilePreview> {
        match &self.content {
            ActiveContent::ThemePreview(t) => Some(t),
            _ => None,
        }
    }

    /// Returns a reference to the video-viewer [`PlaybackSponsoredOverlay`].
    #[must_use]
    pub const fn playback_sponsored(&self) -> &PlaybackSponsoredOverlay {
        &self.playback_sponsored
    }

    /// Returns a mutable reference to the video-viewer [`PlaybackSponsoredOverlay`].
    pub fn playback_sponsored_mut(&mut self) -> &mut PlaybackSponsoredOverlay {
        &mut self.playback_sponsored
    }

    /// Opens the viewer for `item_id` of chat `peer_id`; for a media that is in more than one
    /// message of that chat see [`Self::open_message_item`].
    pub fn open_item(
        &mut self,
        backend: &dyn MediaBackend,
        peer_id: i64,
        item_id: MediaItemId,
        world_now_ms: i64,
    ) -> anyhow::Result<()> {
        let msg_id = backend
            .siblings_in_chat(peer_id, item_id)
            .iter()
            .find(|item| item.id == item_id)
            .map_or(0, |item| item.msg_id);
        self.open_message_item(
            backend,
            MediaRef::new(peer_id, msg_id, item_id),
            world_now_ms,
        )
    }

    /// Opens the viewer for the media of one message, inside the gallery of its chat.
    pub fn open_message_item(
        &mut self,
        backend: &dyn MediaBackend,
        target: MediaRef,
        world_now_ms: i64,
    ) -> anyhow::Result<()> {
        self.open_message_item_at(backend, target, 0, world_now_ms)
    }

    /// Opens the item of one message; a video starts at `position_ms`.
    pub fn open_message_item_at(
        &mut self,
        backend: &dyn MediaBackend,
        target: MediaRef,
        position_ms: i64,
        world_now_ms: i64,
    ) -> anyhow::Result<()> {
        let MediaRef {
            peer_id,
            msg_id,
            id: item_id,
        } = target;
        self.finish_disappearing();
        let disappearing = backend.disappearing_media(target);
        let mut siblings = if disappearing.is_some() {
            Vec::new()
        } else {
            filter_gallery_siblings(backend.siblings_in_chat(peer_id, item_id), item_id)
        };
        if siblings.is_empty()
            && let Some(item) = backend.get_item(target)
        {
            siblings.push(item);
        }
        self.gallery = GalleryNavigator::new(siblings, item_id);
        self.gallery.focus_message(peer_id, msg_id);
        self.disappearing = disappearing
            .zip(self.gallery.current())
            .map(|(media, item)| ShownDisappearing::new(media, item, world_now_ms));
        self.open = !self.gallery.is_empty();
        self.last_world_ms = world_now_ms;
        self.controls_fade = ControlsFade::default();
        self.controls_fade.activate(world_now_ms);
        self.load_current_item(backend, world_now_ms, position_ms, false)
    }

    /// Re-opens a video returning from PiP with the saved [`PipResumeState`].
    pub fn reopen_from_pip(
        &mut self,
        backend: &dyn MediaBackend,
        item: &MediaItem,
        resume: PipResumeState,
        world_now_ms: i64,
    ) -> anyhow::Result<()> {
        self.finish_disappearing();
        self.volume = resume.volume.clamp(0.0, 1.0);
        self.speed = resume.speed.clamp(tg_video::SPEED_MIN, tg_video::SPEED_MAX);
        let mut siblings =
            filter_gallery_siblings(backend.siblings_in_chat(item.peer_id, item.id), item.id);
        if siblings.is_empty() {
            siblings.push(item.clone());
        }
        self.gallery = GalleryNavigator::new(siblings, item.id);
        self.gallery.focus_message(item.peer_id, item.msg_id);
        self.open = !self.gallery.is_empty();
        self.last_world_ms = world_now_ms;
        self.controls_fade = ControlsFade::default();
        self.controls_fade.activate(world_now_ms);
        self.load_current_item(backend, world_now_ms, resume.position_ms, resume.paused)
    }

    /// Takes the photos of a profile that came since the viewer opened.
    pub fn refresh_profile_photos(&mut self, backend: &dyn MediaBackend) {
        let Some((peer_id, id)) = self
            .gallery
            .current()
            .filter(|item| self.open && item.msg_id == 0)
            .map(|item| (item.peer_id, item.id))
        else {
            return;
        };
        let photos = backend.siblings_in_chat(peer_id, id);
        if photos.len() > self.gallery.len() && photos.iter().any(|item| item.id == id) {
            self.gallery = GalleryNavigator::new(photos, id);
        }
    }

    /// Takes over what came to the chat and what was deleted since (`refreshMediaViewer`).
    fn follow_chat(&mut self, backend: &dyn MediaBackend) {
        let Some(shown) = self
            .gallery
            .current()
            .filter(|item| item.msg_id != 0 && self.disappearing.is_none())
            .map(MediaItem::media_ref)
        else {
            return;
        };
        let items = backend.siblings_in_chat(shown.peer_id, shown.id);
        let items = filter_gallery_siblings(items, shown.id);
        if items.iter().any(|item| item.media_ref() == shown) {
            self.gallery = GalleryNavigator::new(items, shown.id);
            self.gallery.focus_message(shown.peer_id, shown.msg_id);
        }
    }

    /// Whether the message on show was there when it was opened and is not any more.
    fn is_message_deleted(&self, backend: &dyn MediaBackend) -> bool {
        let shown = self.gallery.current().map(MediaItem::media_ref);
        self.message_known && shown.is_some_and(|item| backend.get_item(item).is_none())
    }

    /// Navigates gallery by `delta` (`-1` previous, `+1` next) and reloads the active media.
    pub fn navigate(&mut self, backend: &dyn MediaBackend, delta: i32, world_now_ms: i64) -> bool {
        let target = usize::try_from(self.gallery.current_index() as i64 + i64::from(delta))
            .ok()
            .and_then(|index| self.gallery.items().get(index))
            .map(MediaItem::media_ref);
        self.follow_chat(backend);
        // A click in the album strip means this picture, wherever it is now.
        let items = self.gallery.items();
        let far = target.filter(|_| delta.abs() > 1);
        let moved = match items.iter().position(|item| Some(item.media_ref()) == far) {
            Some(index) => self.gallery.jump_to(index),
            None => self.gallery.move_by(delta.signum()),
        };
        if !moved {
            return false;
        }
        let _ = self.load_current_item(backend, world_now_ms, 0, false);
        true
    }

    /// Steps video decoding at `world_now_ms` without rendering UI (useful in tests & screenshots).
    pub fn step_video(&mut self, world_now_ms: i64) {
        self.last_world_ms = world_now_ms;
        self.attach_video_sound();
        if let ActiveContent::Video { player, .. } = &mut self.content {
            let _ = player.step_video(world_now_ms);
            drop_unplayed_audio(player);
            let dur = player
                .total_duration_ms()
                .max(self.gallery.current().map_or(0, |i| i.duration_ms));
            let pos = player.position_ms(world_now_ms);
            let playing = !player.is_paused() && player.stage() == PlayerStage::Started;
            self.controls.update_playback(playing, pos, dur, 1.0);
        }
    }

    /// Whether the video on show could not be loaded any further.
    fn is_stream_failed(&self) -> bool {
        match &self.content {
            ActiveContent::Video { player, .. } => player.stage() == PlayerStage::Failed,
            ActiveContent::Error(_) => (self.gallery.current())
                .is_some_and(|item| matches!(item.kind, MediaItemKind::Video | MediaItemKind::Gif)),
            _ => false,
        }
    }

    /// Play and seek of a video whose stream failed: [`Self::show`] opens it again at
    /// `position_ms`, or where it stopped (`OverlayWidget::restartAtSeekPosition` with
    /// `streamedDocumentLoadFailed`). `false` when nothing failed.
    fn restart_failed(&mut self, position_ms: Option<i64>, world_now_ms: i64) -> bool {
        if !self.is_stream_failed() {
            return false;
        }
        let stopped_at = match &self.content {
            ActiveContent::Video { player, .. } => player.position_ms(world_now_ms),
            _ => self.started_at_ms,
        };
        self.restart_at_ms = Some(position_ms.unwrap_or(stopped_at).max(0));
        self.controls.note_activity(world_now_ms);
        true
    }

    /// `OverlayWidget::restartFailedStreamingAt`: the reader keeps its error, so the video gets a
    /// new one. Full screen stays.
    fn restart_failed_stream(&mut self, backend: &dyn MediaBackend, world_now_ms: i64) {
        let Some(position_ms) = self.restart_at_ms.take() else {
            return;
        };
        if self.is_stream_failed()
            && let Some(item) = self.gallery.current().cloned()
        {
            self.read_item(backend, &item, position_ms, false, world_now_ms);
        }
    }

    /// Seeks the active video to `position_ms`.
    pub fn seek_video(&mut self, position_ms: i64, world_now_ms: i64) {
        if self.restart_failed(Some(position_ms), world_now_ms) {
            return;
        }
        if let ActiveContent::Video { player, .. } = &mut self.content {
            let _ = player.seek(position_ms.max(0), Some(world_now_ms));
            let _ = player.step_video(world_now_ms);
            let dur = player
                .total_duration_ms()
                .max(self.gallery.current().map_or(0, |i| i.duration_ms));
            let playing = !player.is_paused() && player.stage() == PlayerStage::Started;
            self.controls
                .update_playback(playing, position_ms.max(0), dur, 1.0);
        }
    }

    /// Sets video chapter timestamps on the playback controls bar.
    pub fn set_video_timestamps(&mut self, timestamps: Vec<TimestampChapter>) {
        self.controls.timestamps = timestamps;
    }

    fn load_current_item(
        &mut self,
        backend: &dyn MediaBackend,
        world_now_ms: i64,
        start_pos_ms: i64,
        start_paused: bool,
    ) -> anyhow::Result<()> {
        self.more_menu_open = false;
        self.controls.speed_menu_open = false;
        self.caption_expanded = false;
        self.revealed_spoilers.clear();
        self.controls.timestamps.clear();
        self.chapters_of = None;
        self.menu_at = None;
        self.end_space_boost();
        self.restart_at_ms = None;
        self.ocr.reset();
        self.playback_sponsored = PlaybackSponsoredOverlay::new();

        let Some(item) = self.gallery.current().cloned() else {
            self.content = ActiveContent::None;
            self.open = false;
            return Ok(());
        };

        // Self-destructing media ends in its own way, and a message that is being sent gets
        // another id.
        self.message_known = item.msg_id > 0
            && self.disappearing.is_none()
            && backend.get_item(item.media_ref()).is_some();
        let bottom_skip = self.bottom_controls_skip(&item);
        self.zoom.set_content(
            f64::from(item.width.max(1)),
            f64::from(item.height.max(1)),
            item.rotation_degrees,
        );
        self.zoom.resize_viewport(
            f64::from(self.last_viewport_size.x),
            f64::from(self.last_viewport_size.y),
            MIN_USED_TOP,
            bottom_skip,
        );

        match item.kind {
            MediaItemKind::VideoStream => {
                let descriptor = VideoStreamDescriptor {
                    call_id: item.id.0 as i64,
                    access_hash: 0,
                    peer_id: item.peer_id,
                    title: if item.file_name.is_empty() {
                        item.sender_name.clone()
                    } else {
                        item.file_name.clone()
                    },
                    call_link_slug: String::new(),
                    join_msg_id: item.msg_id,
                    rtmp_stream: item.file_name.starts_with("rtmp_"),
                    stream_url: None,
                    stream_dc_id: 0,
                    is_live_story: false,
                };
                self.content = ActiveContent::VideoStream(Box::new(VideoStreamViewer::new(
                    descriptor,
                    self.volume,
                )));
            }
            _ => self.read_item(backend, &item, start_pos_ms, start_paused, world_now_ms),
        }
        Ok(())
    }

    /// Reads and decodes `item`; a video starts at `position_ms`.
    fn read_item(
        &mut self,
        backend: &dyn MediaBackend,
        item: &MediaItem,
        position_ms: i64,
        paused: bool,
        world_now_ms: i64,
    ) {
        self.started_at_ms = position_ms;
        let start = VideoStart {
            position_ms,
            paused,
            volume: self.volume,
            speed: self.speed,
        };
        let reading = backend
            .shared()
            .and_then(|shared| start_reading(shared, item.clone(), start));
        if let ActiveContent::Photo {
            texture: Some(texture),
            ..
        } = &self.content
        {
            self.held = Some((texture.clone(), self.photo_rect, world_now_ms));
        }
        match reading {
            Some(reading) => self.content = ActiveContent::Loading(reading),
            None => {
                let loaded = read_content(backend, item, start);
                self.show_loaded(item, loaded, world_now_ms);
            }
        }
    }

    /// Fits the content of `item` with this size into the window.
    fn fit_content(&mut self, item: &MediaItem, width: u32, height: u32) {
        let bottom_skip = self.bottom_controls_skip(item);
        self.zoom.set_content(
            f64::from(width.max(1)),
            f64::from(height.max(1)),
            item.rotation_degrees,
        );
        self.zoom.resize_viewport(
            f64::from(self.last_viewport_size.x),
            f64::from(self.last_viewport_size.y),
            MIN_USED_TOP,
            bottom_skip,
        );
    }

    /// Shows content that was read.
    fn show_loaded(&mut self, item: &MediaItem, loaded: LoadedContent, world_now_ms: i64) {
        self.held = None;
        self.content = match loaded {
            LoadedContent::Photo(img) => {
                self.fit_content(item, img.width(), img.height());
                ActiveContent::Photo {
                    base_image: img,
                    texture: None,
                    rendered_rotation: -1,
                    rendered_flip_h: false,
                    rendered_flip_v: false,
                    has_alpha: item.has_alpha,
                }
            }
            LoadedContent::Video(mut player, start) => {
                if let Some(output) = &self.video_sound
                    && player.wants_audio_output()
                {
                    player.attach_audio(output.player_audio());
                }
                let full_screen = self.zoom.full_screen_video;
                if let Some(size) = player.info().video.as_ref().map(|video| video.size) {
                    self.fit_content(item, size.width, size.height);
                }
                if full_screen && !self.zoom.full_screen_video {
                    // The same video again (`restoreReplacedStreaming`).
                    self.toggle_fullscreen_video();
                }
                // They may have been changed while the video was read.
                let _ = player.set_volume(self.volume);
                let _ = player.set_speed(self.speed, world_now_ms);
                if start.paused {
                    player.pause(world_now_ms);
                } else {
                    player.start(world_now_ms);
                }
                let _ = player.step_video(world_now_ms);
                let dur = player.total_duration_ms().max(item.duration_ms);
                self.controls.set_volume(self.volume);
                self.controls.set_speed(self.speed);
                self.controls.in_fullscreen = self.zoom.full_screen_video;
                self.controls.opacity = 1.0;
                self.controls.note_activity(world_now_ms);
                self.controls
                    .update_playback(!start.paused, start.position_ms.max(0), dur, 1.0);
                ActiveContent::Video {
                    player,
                    texture: None,
                    rendered_rotation: self.zoom.rotation,
                    rendered_flip_h: self.zoom.flip_h,
                    rendered_flip_v: self.zoom.flip_v,
                }
            }
            LoadedContent::Theme(preview) => ActiveContent::ThemePreview(preview),
            LoadedContent::Failed(text) => ActiveContent::Error(text),
        };
    }

    /// Takes what other threads finished: the content, album pictures and a copy.
    fn take_loaded(&mut self, ctx: &egui::Context, world_now_ms: i64) {
        let read = match &self.content {
            ActiveContent::Loading(reading) => match reading.try_recv() {
                Ok(loaded) => Some(loaded),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(LoadedContent::Failed("Failed to load the file".to_owned()))
                }
            },
            _ => None,
        };
        if let Some(loaded) = read
            && let Some(item) = self.gallery.current().cloned()
        {
            self.show_loaded(&item, loaded, world_now_ms);
        }
        for (id, picture) in self.thumb_loader.take_ready() {
            self.group_thumbs.remember(ctx, id, &picture);
        }
        if let Some(copying) = &self.copying
            && let Ok(copied) = copying.try_recv()
        {
            self.copying = None;
            self.copied(copied, world_now_ms);
        }
        if matches!(self.content, ActiveContent::Loading(_))
            || self.thumb_loader.is_loading()
            || self.copying.is_some()
        {
            ctx.request_repaint_after(LOADING_REPAINT);
        }
    }

    /// The middle of a character of the caption on the screen.
    #[cfg(test)]
    fn caption_position(&self, character: usize) -> Option<Pos2> {
        let (rect, galley) = self.caption_drawn.as_ref()?;
        let at = galley.pos_from_cursor(egui::text::CCursor::new(character));
        Some(rect.min + at.center().to_vec2() + Vec2::new(2.0, 0.0))
    }

    /// Whether the file is still being read.
    #[must_use]
    pub const fn is_loading(&self) -> bool {
        matches!(self.content, ActiveContent::Loading(_))
    }

    fn show_toast(&mut self, text: impl Into<String>, now_ms: i64) {
        let Some(text) = tg_app_core::user_error::visible_toast_text(text.into()) else {
            return;
        };
        self.toast = Some(ToastBanner {
            text,
            shown_at_ms: now_ms,
        });
    }

    /// Renders the fullscreen media viewer overlay over `viewport_rect` and returns emitted events.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        viewport_rect: Rect,
        backend: &dyn MediaBackend,
        world_now_ms: i64,
    ) -> Vec<OverlayEvent> {
        let mut events = Vec::new();
        if !self.open {
            return events;
        }
        self.last_world_ms = world_now_ms;

        // Track viewport resize.
        let vp_size = viewport_rect.size();
        if (vp_size - self.last_viewport_size).length_sq() > 1.0 {
            self.last_viewport_size = vp_size;
            let bottom_skip = self
                .gallery
                .current()
                .map_or(0.0, |i| self.bottom_controls_skip(i));
            self.zoom.resize_viewport(
                f64::from(vp_size.x),
                f64::from(vp_size.y),
                MIN_USED_TOP,
                bottom_skip,
            );
        }

        // `OverlayWidget::setSession`: `itemRemoved` of the shown message closes the viewer.
        if self.is_message_deleted(backend) {
            self.close();
            events.push(OverlayEvent::Closed);
            return events;
        }

        self.restart_failed_stream(backend, world_now_ms);
        self.take_loaded(ctx, world_now_ms);
        // Advance video streaming & upload frame texture.
        self.update_active_texture(ctx, world_now_ms);
        self.step_disappearing(ctx, world_now_ms);
        if !self.open {
            events.push(OverlayEvent::Closed);
            return events;
        }

        // Handle keyboard shortcuts (`OverlayWidget::handleKeyPress`).
        let over = tg_ui::over::Over::page(ctx, "tg_media_view_overlay");
        self.handle_keyboard(ctx, &over, backend, world_now_ms, &mut events);
        if !self.open {
            return events;
        }

        let Some(mut item) = self.gallery.current().cloned() else {
            self.close();
            events.push(OverlayEvent::Closed);
            return events;
        };
        if let Some(date_text) = self
            .disappearing
            .and_then(|shown| shown.date_text(&item.date_text, world_now_ms))
        {
            item.date_text = date_text;
        }
        // `OverlayWidget::refreshCaption`: the times in the caption of a video.
        if item.kind == MediaItemKind::Video
            && let Ok(last_second) = u32::try_from(item.duration_ms / 1000)
            && let Some(linked) =
                tg_text::timestamps::add_timestamp_links(&item.caption, last_second, |_| {
                    String::new()
                })
        {
            item.caption = linked;
        }
        self.refresh_chapters(&item);

        ensure_tdesktop_fonts(ctx);
        let colors = MediaColors::from_ctx(ctx);
        let mv_bg = colors.color_or("mediaviewBg", MEDIAVIEW_BG);
        let mv_video_bg = colors.color_or("mediaviewVideoBg", MEDIAVIEW_VIDEO_BG);
        let mv_control_bg = colors.color_or("mediaviewControlBg", MEDIAVIEW_CONTROL_BG);
        let mv_control_fg = colors.color_or("mediaviewControlFg", MEDIAVIEW_CONTROL_FG);
        let mv_menu_bg = colors.color_or("mediaviewMenuBg", MEDIAVIEW_MENU_BG);
        let mv_save_bg = colors.color_or("mediaviewSaveMsgBg", MEDIAVIEW_SAVE_MSG_BG);
        let mv_save_fg = colors.color_or("mediaviewSaveMsgFg", MEDIAVIEW_SAVE_MSG_FG);

        Area::new(Id::unique("tg_media_view_overlay"))
            .order(Order::Foreground)
            .fade_in(false)
            .fixed_pos(viewport_rect.min)
            .show(ctx, |ui| {
                ui.set_clip_rect(viewport_rect);
                let (_, bg_resp) =
                    ui.allocate_exact_size(viewport_rect.size(), Sense::click_and_drag());
                let painter = ui.painter().clone();

                // Backdrop (`mediaviewVideoBg` in fullscreen video, otherwise `mediaviewBg`).
                let bg_color = if self.zoom.full_screen_video {
                    mv_video_bg
                } else {
                    mv_bg
                };
                painter.rect_filled(viewport_rect, CornerRadius::ZERO, bg_color);

                // Mouse wheel: Ctrl+Wheel zooms around cursor; plain wheel navigates gallery.
                let (scroll_delta, ctrl_down, pointer_pos) = ctx.input(|i| {
                    (
                        i.smooth_scroll_delta,
                        i.modifiers.ctrl || i.modifiers.command,
                        i.pointer.hover_pos(),
                    )
                });
                if scroll_delta.y.abs() > 1.0 && ui.rect_contains_pointer(viewport_rect) {
                    if ctrl_down {
                        let anchor = pointer_pos.map(|p| {
                            (
                                f64::from(p.x - viewport_rect.min.x),
                                f64::from(p.y - viewport_rect.min.y),
                            )
                        });
                        if scroll_delta.y > 0.0 {
                            self.zoom.zoom_in(anchor);
                        } else {
                            self.zoom.zoom_out(anchor);
                        }
                    } else if !self.zoom.can_drag() {
                        if scroll_delta.y < -18.0 {
                            self.navigate(backend, 1, world_now_ms);
                        } else if scroll_delta.y > 18.0 {
                            self.navigate(backend, -1, world_now_ms);
                        }
                    }
                }

                // Content rect in global viewport coordinates.
                let content_rect = self
                    .zoom
                    .content_rect()
                    .translate(viewport_rect.min.to_vec2());

                // Paint photo/video frame, live video stream, theme preview card, or error card.
                let mut stream_actions = Vec::new();
                let mut theme_preview_action = None;
                let mut theme_preview_rect = None;
                let is_stream_mode = matches!(self.content, ActiveContent::VideoStream(_));
                let is_theme_preview = matches!(self.content, ActiveContent::ThemePreview(_));

                match &mut self.content {
                    ActiveContent::Photo {
                        texture: Some(tex),
                        has_alpha,
                        ..
                    } => {
                        self.photo_rect = content_rect;
                        if *has_alpha {
                            paint_transparent_checkerboard(&painter, content_rect, 12.0, &colors);
                        }
                        painter.image(
                            tex.id(),
                            content_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    ActiveContent::Video {
                        texture: Some(tex), ..
                    } => {
                        painter.image(
                            tex.id(),
                            content_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    ActiveContent::VideoStream(stream) => {
                        stream_actions = stream.show(ui, viewport_rect, world_now_ms);
                    }
                    ActiveContent::ThemePreview(preview) => {
                        theme_preview_action = preview.show(ui, viewport_rect);
                        theme_preview_rect = Some(preview.last_card_rect());
                    }
                    ActiveContent::Error(msg) => {
                        let card =
                            Rect::from_center_size(viewport_rect.center(), Vec2::new(380.0, 110.0));
                        painter.rect_filled(card, CornerRadius::same(10), mv_menu_bg);
                        painter.text(
                            card.center(),
                            Align2::CENTER_CENTER,
                            msg.as_str(),
                            font_id_from_style(st::mediaview_font),
                            mv_control_fg,
                        );
                    }
                    ActiveContent::Loading(_)
                        if let Some((texture, rect, since)) = &self.held
                            && world_now_ms - since < HELD_PICTURE_MS =>
                    {
                        let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                        painter.image(texture.id(), *rect, whole, Color32::WHITE);
                    }
                    _ => {
                        let card =
                            Rect::from_center_size(viewport_rect.center(), Vec2::new(220.0, 64.0));
                        painter.rect_filled(card, CornerRadius::same(8), mv_control_bg);
                        painter.text(
                            card.center(),
                            Align2::CENTER_CENTER,
                            tg_lang::tr::lng_contacts_loading(),
                            font_id_from_style(st::mediaview_font),
                            mv_control_fg,
                        );
                    }
                }

                if !is_stream_mode && !is_theme_preview && !self.zoom.full_screen_video {
                    let mut shadows = painter.clone();
                    shadows.multiply_opacity(self.controls_opacity());
                    Self::paint_shadows(&shadows, viewport_rect, content_rect);
                }

                for act in stream_actions {
                    if matches!(act, VideoStreamAction::Close) {
                        self.close();
                        events.push(OverlayEvent::VideoStream(act));
                        events.push(OverlayEvent::Closed);
                        return;
                    }
                    if let VideoStreamAction::SetVolume(vol) = act {
                        self.set_shared_volume(vol);
                    }
                    events.push(OverlayEvent::VideoStream(act));
                }

                if let Some(action) = theme_preview_action {
                    match action {
                        ThemePreviewAction::Cancel => {
                            self.close();
                            events.push(OverlayEvent::Closed);
                            return;
                        }
                        ThemePreviewAction::Share(_) => {
                            events.push(OverlayEvent::Forward(item.media_ref()));
                        }
                        ThemePreviewAction::Apply {
                            item_id,
                            theme_name,
                            raw_bytes,
                        } => {
                            self.show_toast(format!("Applied theme: {theme_name}"), world_now_ms);
                            events.push(OverlayEvent::ApplyThemePreview {
                                item_id,
                                theme_name,
                                raw_bytes,
                            });
                        }
                    }
                }

                // Pan dragging when zoomed in, double-click zoom reset / fullscreen video,
                // or OCR text selection dragging when OCR mode is active over a photo.
                let mut ocr_consumed_pointer = false;
                if self.ocr.active
                    && matches!(self.content, ActiveContent::Photo { .. })
                    && self.ocr.result.is_some()
                {
                    ocr_consumed_pointer = self.paint_and_handle_ocr_overlay(
                        ui,
                        viewport_rect,
                        content_rect,
                        &colors,
                        world_now_ms,
                    );
                }

                if !ocr_consumed_pointer {
                    if bg_resp.dragged() && self.zoom.can_drag() {
                        let d = bg_resp.drag_delta();
                        self.zoom.drag_by(f64::from(d.x), f64::from(d.y));
                        ctx.set_cursor_icon(CursorIcon::Grabbing);
                    } else if bg_resp.hovered()
                        && self.zoom.can_drag()
                        && pointer_pos.is_some_and(|p| content_rect.contains(p))
                    {
                        ctx.set_cursor_icon(CursorIcon::Grab);
                    }

                    if bg_resp.double_clicked() {
                        if item.kind.shows_playback_controls() {
                            self.zoom
                                .toggle_fullscreen_video(self.bottom_controls_skip(&item));
                            self.controls.in_fullscreen = self.zoom.full_screen_video;
                            // Its first click paused the video (`handleDoubleClick`).
                            self.toggle_video_play_pause(world_now_ms);
                        } else {
                            self.zoom.zoom_reset();
                        }
                    } else if bg_resp.middle_clicked() {
                        self.zoom.zoom_reset();
                    } else if bg_resp.secondary_clicked()
                        && let Some(pos) = bg_resp.interact_pointer_pos()
                        && content_rect.contains(pos)
                        && !is_stream_mode
                        && !is_theme_preview
                        && pos.y > viewport_rect.min.y + st::mediaview_title_button.height.0 as f32
                    {
                        // `OverlayWidget::handleContextMenu`.
                        self.more_menu_open = true;
                        self.menu_at = Some(pos);
                    } else if bg_resp.clicked()
                        && let Some(pos) = bg_resp.interact_pointer_pos()
                    {
                        if self.more_menu_open {
                            self.more_menu_open = false;
                        } else if let Some(tp_rect) = theme_preview_rect {
                            if !tp_rect.contains(pos) {
                                self.close();
                                events.push(OverlayEvent::Closed);
                                return;
                            }
                        } else if !is_stream_mode
                            && !content_rect.contains(pos)
                            && !self.zoom.full_screen_video
                        {
                            self.close();
                            events.push(OverlayEvent::Closed);
                            return;
                        } else if item.kind.shows_playback_controls() {
                            self.toggle_video_play_pause(world_now_ms);
                        }
                    }
                }

                // Track pointer activity for controls fade.
                let (pointer_moved, pointer_down) = ctx.input(|i| {
                    (
                        i.pointer.delta().length_sq() > 0.5,
                        i.pointer.any_down() || i.pointer.any_pressed(),
                    )
                });
                if pointer_moved {
                    self.controls.note_activity(world_now_ms);
                    self.controls_fade.activate(world_now_ms);
                }
                self.controls
                    .step_fade(world_now_ms, !self.zoom.full_screen_video);
                let chrome_opacity = self
                    .controls_fade
                    .step(world_now_ms, self.more_menu_open || pointer_down);
                if self.controls_fade.is_animating(world_now_ms) {
                    ctx.request_repaint();
                }
                let mut chrome_painter = painter.clone();
                chrome_painter.multiply_opacity(chrome_opacity);

                // ── Left / Right gallery navigation (`_leftNav` / `_rightNav`): 90 px wide zones
                // along the screen edges, `mediaviewHeaderTop` away from the top and bottom; the
                // 36 px circle shows only under the mouse (`OverlayWidget::paintControls`). ──
                if !self.zoom.full_screen_video {
                    let nav_w = st::mediaview_control_size.0 as f32;
                    let nav_skip = st::mediaview_header_top.0 as f32;
                    let over_d = st::mediaview_icon_over.0 as f32;
                    let zone_h = (viewport_rect.height() - 2.0 * nav_skip).max(0.0);
                    let navs = [
                        (
                            -1,
                            self.gallery.can_prev(),
                            viewport_rect.min.x,
                            &st::mediaview_left,
                            "mv_nav_prev",
                        ),
                        (
                            1,
                            self.gallery.can_next(),
                            viewport_rect.max.x - nav_w,
                            &st::mediaview_right,
                            "mv_nav_next",
                        ),
                    ];
                    for (delta, enabled, x, icon, id) in navs {
                        if !enabled {
                            continue;
                        }
                        let zone = Rect::from_min_size(
                            Pos2::new(x, viewport_rect.min.y + nav_skip),
                            Vec2::new(nav_w, zone_h),
                        );
                        let resp = ui.interact(zone, Id::unique(id), Sense::click());
                        let hovered = resp.hovered();
                        if hovered {
                            chrome_painter.circle_filled(
                                zone.center(),
                                over_d * 0.5,
                                mv_control_bg,
                            );
                        }
                        paint_centered_style_icon_alpha(
                            ctx,
                            &chrome_painter,
                            icon,
                            zone,
                            &colors,
                            control_opacity(hovered),
                        );
                        if resp.clicked() {
                            self.navigate(backend, delta, world_now_ms);
                        }
                    }
                }

                // ── Window title buttons in the top-right corner (`mediaviewTitle`): minimize,
                // maximize / restore and close over their own shadows; no top bar. ──
                ui.scope(|ui| {
                    ui.multiply_opacity(chrome_opacity);
                    self.paint_title_controls(ui, viewport_rect, &colors, &mut events);
                });
                if let Some(shown) = &self.disappearing {
                    shown.paint_badge(ui, viewport_rect, item.kind, &colors);
                }
                if !self.open {
                    return;
                }

                // Footer texts bottom-left (`_headerNav`, `_nameNav`, `_dateNav`).
                let show_footer =
                    !self.zoom.full_screen_video && !is_stream_mode && !is_theme_preview;
                let footer =
                    FooterLayout::compute(ui, viewport_rect, &self.header_text(&item), &item);
                // `OverlayWidget::resizeCenteredControls`: the album strip and the caption keep
                // clear of the footer texts on both sides.
                let bottom_skip = (footer.right() - viewport_rect.min.x)
                    + st::mediaview_caption_margin.width.0 as f32;
                let centered_w = (viewport_rect.width() - 2.0 * bottom_skip)
                    .max(st::msg_min_width.0 as f32 + 2.0 * MEDIAVIEW_CAPTION_PAD_X);
                let album = album_strip_range(self.gallery.items(), self.gallery.current_index());
                let thumbs_top = (!self.zoom.full_screen_video && album.is_some())
                    .then(|| viewport_rect.max.y - GroupThumbsStrip::height());

                // ── Video PlaybackControls (`refreshClipControllerGeometry`): centered,
                // `mediaviewCaptionPadding.bottom` above the album strip or the screen bottom. ──
                let mut caption_bottom = thumbs_top
                    .unwrap_or(viewport_rect.max.y - st::mediaview_caption_margin.height.0 as f32);
                if item.kind.shows_playback_controls() {
                    let controller_bottom = if self.zoom.full_screen_video {
                        viewport_rect.max.y
                    } else {
                        thumbs_top.unwrap_or(viewport_rect.max.y)
                    };
                    let controls_margin =
                        viewport_rect.max.y - controller_bottom + MEDIAVIEW_CAPTION_PAD_Y;
                    let controls_rect = self.controls.layout_rect(viewport_rect, controls_margin);
                    let sponsored_events =
                        self.playback_sponsored
                            .show(ui, controls_rect, world_now_ms);
                    for ev in sponsored_events {
                        events.push(OverlayEvent::Sponsored(ev));
                    }
                    let actions =
                        self.controls
                            .show(ui, controls_rect, Id::unique("mv_playback_controls"));
                    caption_bottom =
                        controls_rect.min.y - st::mediaview_caption_margin.height.0 as f32;
                    for action in actions {
                        self.handle_playback_action(
                            action,
                            viewport_rect,
                            &item,
                            world_now_ms,
                            &mut events,
                        );
                    }
                }

                // ── Album thumbnails (`media_view_group_thumbs`) at the very bottom, between the
                // footer texts and the buttons: only the current message's album. ──
                if let (Some(album), Some(top)) = (album, thumbs_top) {
                    let missing = self.gallery.items()[album.clone()]
                        .iter()
                        .map(|item| item.id)
                        .filter(|id| !self.group_thumbs.has_thumb(*id))
                        .collect();
                    self.thumb_loader.request(backend, missing);
                    let strip_rect = Rect::from_min_size(
                        Pos2::new(viewport_rect.center().x - centered_w * 0.5, top),
                        Vec2::new(centered_w, GroupThumbsStrip::height()),
                    );
                    let picked = ui
                        .scope(|ui| {
                            ui.multiply_opacity(chrome_opacity);
                            self.group_thumbs.show(
                                ui,
                                strip_rect,
                                &self.gallery.items()[album.clone()],
                                self.gallery.current_index() - album.start,
                            )
                        })
                        .inner
                        .map(|i| i + album.start);
                    if let Some(target_idx) = picked {
                        let delta = target_idx as i32 - self.gallery.current_index() as i32;
                        if delta != 0 {
                            self.navigate(backend, delta, world_now_ms);
                        }
                    }
                } else {
                    self.group_thumbs.clear();
                }

                // ── Caption with rich entities (`refreshCaptionGeometry`) ──
                if !self.zoom.full_screen_video && !item.caption.text.is_empty() {
                    let max_text_w = centered_w - 2.0 * MEDIAVIEW_CAPTION_PAD_X;
                    ui.scope(|ui| {
                        ui.multiply_opacity(chrome_opacity);
                        self.paint_caption(
                            ui,
                            &mut events,
                            world_now_ms,
                            viewport_rect,
                            &item.caption,
                            caption_bottom,
                            max_text_w,
                            &colors,
                        );
                    });
                }

                // ── Footer texts bottom-left + buttons bottom-right ──
                if show_footer {
                    ui.scope(|ui| {
                        ui.multiply_opacity(chrome_opacity);
                        self.paint_footer(ui, &footer, &item, backend, &mut events);
                    });
                    if self.open {
                        ui.scope(|ui| {
                            ui.multiply_opacity(chrome_opacity);
                            self.paint_bottom_actions(
                                ui,
                                viewport_rect,
                                &item,
                                backend,
                                &colors,
                                world_now_ms,
                                &mut events,
                            );
                        });
                    }
                }
                if !self.open {
                    return;
                }

                // ── Save/Copy toast banner (`st::mediaviewSaveMsgCheck` + `mediaviewSaveMsgStyle`) ──
                if let Some(toast) = &self.toast {
                    let elapsed = (world_now_ms - toast.shown_at_ms).max(0) as u64;
                    if elapsed < MEDIAVIEW_SAVE_MSG_SHOWN_MS + 500 {
                        let alpha = if elapsed <= MEDIAVIEW_SAVE_MSG_SHOWN_MS {
                            1.0
                        } else {
                            1.0 - (elapsed - MEDIAVIEW_SAVE_MSG_SHOWN_MS) as f32 / 500.0
                        };
                        let toast_rect = Rect::from_center_size(
                            Pos2::new(viewport_rect.center().x, viewport_rect.min.y + 84.0),
                            Vec2::new(340.0, 44.0),
                        );
                        painter.rect_filled(
                            toast_rect,
                            CornerRadius::same(8),
                            with_opacity(mv_save_bg, alpha),
                        );
                        let check_rect = Rect::from_min_size(
                            Pos2::new(toast_rect.min.x + 12.0, toast_rect.center().y - 12.0),
                            Vec2::splat(24.0),
                        );
                        paint_centered_style_icon_alpha(
                            ctx,
                            &painter,
                            &st::mediaview_save_msg_check,
                            check_rect,
                            &colors,
                            alpha,
                        );
                        painter.text(
                            Pos2::new(check_rect.max.x + 8.0, toast_rect.center().y),
                            Align2::LEFT_CENTER,
                            &toast.text,
                            font_id_from_style(st::mediaview_font),
                            with_opacity(mv_save_fg, alpha),
                        );
                    }
                }
            });

        events
    }

    fn update_active_texture(&mut self, ctx: &egui::Context, world_now_ms: i64) {
        self.attach_video_sound();
        let rot = self.zoom.rotation;
        let fh = self.zoom.flip_h;
        let fv = self.zoom.flip_v;
        let album_item = self
            .gallery
            .current()
            .filter(|i| i.grouped_id.is_some())
            .map(|i| i.id);

        match &mut self.content {
            ActiveContent::Photo {
                base_image,
                texture,
                rendered_rotation,
                rendered_flip_h,
                rendered_flip_v,
                ..
            } => {
                if let Some(id) = album_item {
                    self.group_thumbs.remember(ctx, id, base_image);
                }
                if texture.is_none()
                    || *rendered_rotation != rot
                    || *rendered_flip_h != fh
                    || *rendered_flip_v != fv
                {
                    let transformed = transform_dynamic_image(base_image, rot, fh, fv);
                    let rgba = transformed.to_rgba8();
                    let img = ColorImage::from_rgba_unmultiplied(
                        [rgba.width() as usize, rgba.height() as usize],
                        rgba.as_raw(),
                    );
                    if let Some(tex) = texture {
                        tex.set(img, TextureOptions::LINEAR);
                    } else {
                        *texture = Some(ctx.load_texture(
                            "tg_media_view_photo",
                            img,
                            TextureOptions::LINEAR,
                        ));
                    }
                    *rendered_rotation = rot;
                    *rendered_flip_h = fh;
                    *rendered_flip_v = fv;
                }
            }
            ActiveContent::Video {
                player,
                texture,
                rendered_rotation,
                rendered_flip_h,
                rendered_flip_v,
            } => {
                let was_active = player.is_active();
                let outcome = player.step_video(world_now_ms);
                if was_active && player.stage() == PlayerStage::Failed {
                    // The play button shows that it stopped (`handleStreamingError`).
                    self.controls.note_activity(world_now_ms);
                    self.controls_fade.activate(world_now_ms);
                    ctx.request_repaint();
                }
                drop_unplayed_audio(player);
                let repaint_after = next_step_delay(outcome.as_ref().ok());
                let needs_transform_refresh =
                    *rendered_rotation != rot || *rendered_flip_h != fh || *rendered_flip_v != fv;

                // The presented frame is shared with the player (no copy) and converted once.
                let frame_to_upload = match outcome {
                    Ok(FramePopOutcome::Ready { frame, .. }) => Some(frame),
                    _ if texture.is_none() || needs_transform_refresh => {
                        player.current_video_frame_shared()
                    }
                    _ => None,
                };

                if let Some(img) = frame_to_upload
                    .as_deref()
                    .and_then(|frame| frame_color_image(frame, rot, fh, fv))
                {
                    if let Some(tex) = texture {
                        tex.set(img, TextureOptions::LINEAR);
                    } else {
                        *texture = Some(ctx.load_texture(
                            "tg_media_view_video",
                            img,
                            TextureOptions::LINEAR,
                        ));
                    }
                    *rendered_rotation = rot;
                    *rendered_flip_h = fh;
                    *rendered_flip_v = fv;
                }

                let dur = player
                    .total_duration_ms()
                    .max(self.gallery.current().map_or(0, |i| i.duration_ms));
                let pos = player.position_ms(world_now_ms);
                let playing = !player.is_paused() && player.stage() == PlayerStage::Started;
                self.controls.update_playback(playing, pos, dur, 1.0);
                if playing {
                    ctx.request_repaint_after(repaint_after);
                }
            }
            ActiveContent::None
            | ActiveContent::Loading(_)
            | ActiveContent::VideoStream(_)
            | ActiveContent::ThemePreview(_)
            | ActiveContent::Error(_) => {}
        }
    }

    fn handle_keyboard(
        &mut self,
        ctx: &egui::Context,
        over: &tg_ui::over::Over,
        backend: &dyn MediaBackend,
        world_now_ms: i64,
        events: &mut Vec<OverlayEvent>,
    ) {
        let is_video =
            matches!(self.content, ActiveContent::Video { .. }) || self.is_stream_failed();
        let (
            left,
            right,
            space,
            k_key,
            j_key,
            l_key,
            h_key,
            v_key,
            plus,
            minus,
            zero,
            save,
            copy,
            ctrl,
            alt,
        ) = ctx.input(|i| {
            let ctrl = i.modifiers.ctrl || i.modifiers.command;
            let alt = i.modifiers.alt;
            (
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::ArrowRight),
                i.key_pressed(Key::Space),
                i.key_pressed(Key::K),
                i.key_pressed(Key::J),
                i.key_pressed(Key::L),
                i.key_pressed(Key::H),
                i.key_pressed(Key::V),
                [Key::Plus, Key::Equals, Key::CloseBracket]
                    .into_iter()
                    .any(|key| i.key_pressed(key))
                    || i.events
                        .iter()
                        .any(|e| matches!(e, egui::Event::Text(t) if t == "*")),
                i.key_pressed(Key::Minus),
                i.key_pressed(Key::Num0),
                ctrl && i.key_pressed(Key::S),
                tg_ui::clipboard::copy_requested(i),
                ctrl,
                alt,
            )
        });

        // Alt+Left goes to the timestamp before in a video that has them.
        let to_timestamp = is_video && alt && left && !self.controls.timestamps.is_empty();
        if !to_timestamp && over.back() {
            if self.more_menu_open {
                self.more_menu_open = false;
            } else if self.ocr.active {
                if !self.ocr.selection.clear() {
                    self.ocr.active = false;
                }
            } else if self.zoom.full_screen_video {
                let skip = self
                    .gallery
                    .current()
                    .map_or(0.0, |i| self.bottom_controls_skip(i));
                self.zoom.toggle_fullscreen_video(skip);
                self.controls.in_fullscreen = false;
            } else {
                self.close();
                events.push(OverlayEvent::Closed);
            }
            return;
        }

        if ctrl && ctx.input(|i| i.key_pressed(Key::A)) && self.ocr.active {
            if let Some(ref res) = self.ocr.result {
                self.ocr.selection.select_all(res);
            }
            return;
        }

        if save && let Some(item) = self.gallery.current().cloned() {
            self.trigger_save(&item, backend, world_now_ms, events);
            return;
        }
        if copy {
            if self.ocr.active
                && let Some(text) = self.ocr.copyable_text()
            {
                ctx.copy_text(text);
                self.show_toast(strings::OCR_TEXT_COPIED_TOAST, world_now_ms);
                return;
            }
            if let Some(item) = self.gallery.current().cloned() {
                self.trigger_copy(&item, backend, world_now_ms, events);
                return;
            }
        }

        if is_video {
            let (full, enter, star, digit) = ctx.input(|i| {
                let enter = i.key_pressed(Key::Enter);
                let digit = (0..10).find(|&n| i.key_pressed(DIGITS[n]));
                let by_f = ctrl && i.key_pressed(Key::F);
                (by_f || (enter && (ctrl || alt)), enter, ctrl, digit)
            });
            if full {
                self.toggle_fullscreen_video();
                return;
            }
            if self.space_boost(ctx, space, world_now_ms) {
                return;
            }
            if k_key || enter {
                self.toggle_video_play_pause(world_now_ms);
                return;
            }
            if self.zoom.full_screen_video
                && !star
                && let Some(tenth) = digit
            {
                let total = self.controls.duration_ms;
                self.seek_video(total * tenth as i64 / 10, world_now_ms);
                self.controls.note_activity(world_now_ms);
                return;
            }
            if j_key {
                self.seek_relative(-SEEK_STEP_LONG_MS, world_now_ms);
                return;
            }
            if l_key {
                self.seek_relative(SEEK_STEP_LONG_MS, world_now_ms);
                return;
            }
            if alt && (left || right) && !self.controls.timestamps.is_empty() {
                let progress = self.controls.displayed_progress();
                let target_pos = if right {
                    self.controls.next_timestamp(progress).map(|t| t.position)
                } else {
                    self.controls
                        .prev_timestamp(progress)
                        .map(|t| t.position)
                        .or(Some(0.0))
                };
                if let Some(frac) = target_pos {
                    let target_ms = (frac * self.controls.duration_ms as f64).round() as i64;
                    self.seek_video(target_ms, world_now_ms);
                }
                return;
            }
            if self.zoom.full_screen_video && (left || right) {
                let delta = if right {
                    SEEK_STEP_SHORT_MS
                } else {
                    -SEEK_STEP_SHORT_MS
                };
                self.seek_relative(delta, world_now_ms);
                return;
            }
        }

        if left {
            self.navigate(backend, -1, world_now_ms);
        } else if right {
            self.navigate(backend, 1, world_now_ms);
        } else if h_key {
            self.zoom.flip_h = !self.zoom.flip_h;
        } else if v_key {
            self.zoom.flip_v = !self.zoom.flip_v;
        } else if ctrl && plus {
            self.zoom.zoom_in(None);
        } else if ctrl && minus {
            self.zoom.zoom_out(None);
        } else if ctrl && zero {
            self.zoom.zoom_reset();
        }
    }

    fn set_playing_speed(&mut self, speed: f64, world_now_ms: i64) {
        self.speed = speed;
        self.controls.set_speed(speed);
        if let ActiveContent::Video { player, .. } = &mut self.content {
            let _ = player.set_speed(speed, world_now_ms);
        }
    }

    fn toggle_fullscreen_video(&mut self) {
        let skip = self.gallery.current();
        let skip = skip.map_or(0.0, |item| self.bottom_controls_skip(item));
        self.zoom.toggle_fullscreen_video(skip);
        self.controls.in_fullscreen = self.zoom.full_screen_video;
    }

    /// The double speed was for the video the space bar was held on: the next one starts as before.
    fn end_space_boost(&mut self) {
        if let Some((_, Some(before))) = self.space_held_since.take() {
            self.speed = before;
            self.controls.set_speed(before);
        }
    }

    /// The space bar pauses when it is let go, and doubles the speed while it is held
    /// (`_speedBoostHoldTimer`). Returns whether it was for the video.
    fn space_boost(&mut self, ctx: &egui::Context, pressed: bool, world_now_ms: i64) -> bool {
        let down = ctx.input(|i| i.key_down(Key::Space));
        match self.space_held_since {
            None if pressed && !down => {
                // Pressed and let go between two frames.
                self.toggle_video_play_pause(world_now_ms);
                true
            }
            None if pressed => {
                self.space_held_since = Some((world_now_ms, None));
                ctx.request_repaint_after(std::time::Duration::from_millis(SPEED_HOLD_MS as u64));
                true
            }
            None => false,
            Some((_, before)) if !down => {
                self.space_held_since = None;
                match before {
                    Some(speed) => self.set_playing_speed(speed, world_now_ms),
                    None => self.toggle_video_play_pause(world_now_ms),
                }
                true
            }
            Some((since, None)) if world_now_ms - since >= SPEED_HOLD_MS => {
                let before = self.controls.speed;
                self.space_held_since = Some((since, Some(before)));
                self.set_playing_speed(SPEED_BOOST, world_now_ms);
                true
            }
            Some(_) => {
                ctx.request_repaint();
                true
            }
        }
    }

    /// A video with sound is open: Picture-in-Picture gives way to it
    /// (`OverlayWidget::restartAtSeekPosition`).
    #[must_use]
    pub fn has_video_sound(&self) -> bool {
        self.open
            && matches!(&self.content, ActiveContent::Video { player, .. }
                if player.has_audio_output())
    }

    /// A call begins or ends: the video that plays waits for its end (`playbackPauseOnCall`,
    /// `playbackResumeOnCall`). Tell it as often as you like.
    pub fn set_in_call(&mut self, in_call: bool) {
        if std::mem::replace(&mut self.in_call, in_call) == in_call {
            return;
        }
        let now_ms = self.last_world_ms;
        let shown = self.gallery.current().map(MediaItem::media_ref);
        let paused_before = self.paused_by_call.take();
        let ActiveContent::Video { player, .. } = &mut self.content else {
            return;
        };
        if !player.has_audio_output() || player.stage() == PlayerStage::Finished {
            return;
        }
        let is_paused = player.is_paused_by_user();
        // One that still loads is paused too: its sound would begin in the call.
        if in_call && !is_paused {
            player.pause(now_ms);
            self.paused_by_call = shown;
        } else if !in_call && is_paused && shown.is_some() && shown == paused_before {
            player.resume(now_ms);
        } else {
            return;
        }
        self.controls.note_activity(now_ms);
        let _ = self.playback_sponsored.set_paused(in_call, now_ms);
    }

    fn toggle_video_play_pause(&mut self, world_now_ms: i64) {
        self.paused_by_call = None;
        let mut now_paused = self.restart_failed(None, world_now_ms).then_some(false);
        if now_paused.is_none()
            && let ActiveContent::Video { player, .. } = &mut self.content
        {
            if player.stage() == PlayerStage::Finished {
                let _ = player.seek(0, Some(world_now_ms));
                player.start(world_now_ms);
                now_paused = Some(false);
            } else if player.is_paused() {
                player.resume(world_now_ms);
                now_paused = Some(false);
            } else {
                player.pause(world_now_ms);
                now_paused = Some(true);
            }
            self.controls.note_activity(world_now_ms);
        }
        if let Some(p) = now_paused {
            let _ = self.playback_sponsored.set_paused(p, world_now_ms);
        }
    }

    fn seek_relative(&mut self, delta_ms: i64, world_now_ms: i64) {
        if let ActiveContent::Video { player, .. } = &mut self.content {
            let dur = player.total_duration_ms().max(0);
            let cur = player.position_ms(world_now_ms);
            let target = (cur + delta_ms).clamp(0, dur.max(0));
            if player.stage() == PlayerStage::Failed {
                self.restart_failed(Some(target), world_now_ms);
                return;
            }
            let _ = player.seek(target, Some(world_now_ms));
            let _ = player.step_video(world_now_ms);
            self.controls.note_activity(world_now_ms);
        }
    }

    /// Height kept free under the content (`OverlayWidget::recountSkipTop`): only a video's
    /// playback controller (plus the album strip under it) takes room; photos use the whole
    /// screen and the footer is drawn over them.
    fn bottom_controls_skip(&self, item: &MediaItem) -> f64 {
        if !item.kind.shows_playback_controls() {
            return 0.0;
        }
        let thumbs =
            if album_strip_range(self.gallery.items(), self.gallery.current_index()).is_some() {
                GroupThumbsStrip::height()
            } else {
                0.0
            };
        f64::from(MEDIAVIEW_CONTROLLER_HEIGHT + 2.0 * MEDIAVIEW_CAPTION_PAD_Y + thumbs)
    }

    fn handle_playback_action(
        &mut self,
        action: PlaybackControlsAction,
        viewport_rect: Rect,
        item: &MediaItem,
        world_now_ms: i64,
        events: &mut Vec<OverlayEvent>,
    ) {
        self.controls.note_activity(world_now_ms);
        match action {
            PlaybackControlsAction::Play => {
                if !self.restart_failed(None, world_now_ms)
                    && let ActiveContent::Video { player, .. } = &mut self.content
                {
                    if player.stage() == PlayerStage::Finished {
                        let _ = player.seek(0, Some(world_now_ms));
                    }
                    player.start(world_now_ms);
                }
                let _ = self.playback_sponsored.set_paused(false, world_now_ms);
            }
            PlaybackControlsAction::Pause => {
                if let ActiveContent::Video { player, .. } = &mut self.content {
                    player.pause(world_now_ms);
                }
                let _ = self.playback_sponsored.set_paused(true, world_now_ms);
            }
            // A stream that failed starts again where the line is let go.
            PlaybackControlsAction::SeekProgress(_) if self.is_stream_failed() => {}
            PlaybackControlsAction::SeekProgress(pos_ms)
            | PlaybackControlsAction::SeekFinished(pos_ms) => {
                self.seek_video(pos_ms, world_now_ms);
            }
            PlaybackControlsAction::VolumeChanged(vol) => {
                self.set_shared_volume(vol);
                if let ActiveContent::Video { player, .. } = &mut self.content {
                    let _ = player.set_volume(vol);
                }
            }
            PlaybackControlsAction::VolumeToggled => {
                self.set_shared_volume(self.controls.volume);
                if let ActiveContent::Video { player, .. } = &mut self.content {
                    let _ = player.set_volume(self.volume);
                }
            }
            PlaybackControlsAction::SpeedChanged(speed) => {
                self.set_playing_speed(speed, world_now_ms);
            }
            PlaybackControlsAction::ToggleFullScreen => {
                self.zoom
                    .toggle_fullscreen_video(self.bottom_controls_skip(item));
                self.controls.in_fullscreen = self.zoom.full_screen_video;
            }
            // The floating window would outlive the message.
            PlaybackControlsAction::ToPictureInPicture if self.disappearing.is_some() => {}
            PlaybackControlsAction::ToPictureInPicture => {
                let prev = std::mem::replace(&mut self.content, ActiveContent::None);
                if let ActiveContent::Video { player, .. } = prev {
                    let screen = PipRect::new(
                        viewport_rect.min.x.round() as i32,
                        viewport_rect.min.y.round() as i32,
                        viewport_rect.width().round() as i32,
                        viewport_rect.height().round() as i32,
                    );
                    let pip = PipWindow::new(item.clone(), *player, screen, self.volume);
                    self.open = false;
                    self.forget_album_pictures();
                    events.push(OverlayEvent::EnterPip(Box::new(pip)));
                } else {
                    self.content = prev;
                }
            }
        }
    }

    /// Header line of the footer (`OverlayWidget::updateHeader`): "Photo N of M" / "File N of M"
    /// inside a list, otherwise "Single Photo" or the file name.
    fn header_text(&self, item: &MediaItem) -> String {
        if self.disappearing.is_some() {
            return ShownDisappearing::header_text(item.kind);
        }
        if let Some(counter) = self.gallery.counter_text() {
            return counter;
        }
        match item.kind {
            MediaItemKind::Photo => tg_lang::tr::lng_mediaview_single_photo(),
            _ if item.file_name.is_empty() => tg_lang::tr::lng_mediaview_doc_image(),
            _ => item.file_name.clone(),
        }
    }

    /// The page of the profile the title leads to (`OverlayWidget::computeOverviewType`): photos
    /// and videos share one here. `None` for GIFs, profile photos and self-destructing media.
    fn overview_tab(&self, item: &MediaItem) -> Option<SharedMediaTab> {
        if item.msg_id <= 0 || self.disappearing.is_some() {
            return None;
        }
        match item.kind {
            MediaItemKind::Photo | MediaItemKind::Video => Some(SharedMediaTab::PhotosVideos),
            MediaItemKind::Document => Some(SharedMediaTab::Files),
            _ => None,
        }
    }

    /// The shadows under the window buttons and the footer, only where they are over the picture
    /// (`RendererSW::paintControlsFade`).
    fn paint_shadows(painter: &egui::Painter, screen: Rect, content: Rect) {
        let clipped = painter.with_clip_rect(content.intersect(screen));
        let top_left = Pos2::new(screen.max.x - SHADOW_TOP.x, screen.min.y);
        let corner = Rect::from_min_size(top_left, SHADOW_TOP);
        let above = Pos2::new(screen.min.x, screen.max.y - SHADOW_BOTTOM);
        let bottom = Rect::from_min_max(above, screen.max);
        for (icon, rect) in [
            (st::mediaview_shadow_top, corner),
            (st::mediaview_shadow_bottom, bottom),
        ] {
            tg_ui::icons::fill_with_style_icon(&clipped, rect, icon, Color32::BLACK);
        }
    }

    /// Marks the times of the caption on the playback line (`refreshTimestampDividers`).
    fn refresh_chapters(&mut self, item: &MediaItem) {
        if item.kind != MediaItemKind::Video || item.duration_ms <= 0 {
            return;
        }
        let known = (item.media_ref(), item.duration_ms);
        if self.chapters_of == Some(known) {
            return;
        }
        self.chapters_of = Some(known);
        let chapters = tg_text::timestamps::chapters(&item.caption, item.duration_ms / 1000);
        self.controls.timestamps = chapters
            .into_iter()
            .map(|(second, label)| TimestampChapter {
                position: second as f64 * 1000.0 / item.duration_ms as f64,
                label,
            })
            .collect();
    }

    /// Minimize, maximize / restore and close in the top-right corner (`mediaviewTitle`,
    /// 44×32 px buttons whose icons carry their own shadow).
    fn paint_title_controls(
        &mut self,
        ui: &mut Ui,
        viewport_rect: Rect,
        colors: &MediaColors<'_>,
        events: &mut Vec<OverlayEvent>,
    ) {
        let ctx = ui.ctx().clone();
        let painter = ui.painter().clone();
        let size = Vec2::new(
            st::mediaview_title_button.width.0 as f32,
            st::mediaview_title_button.height.0 as f32,
        );
        let (fullscreen, maximized) = ctx.input(|i| {
            let v = i.viewport();
            (v.fullscreen.unwrap_or(false), v.maximized.unwrap_or(false))
        });
        let maximize_icon = if fullscreen || maximized {
            &st::mediaview_title_restore
        } else {
            &st::mediaview_title_maximize
        };
        let buttons = [
            (TitleButton::Minimize, &st::mediaview_title_minimize),
            (TitleButton::Maximize, maximize_icon),
            (TitleButton::Close, &st::mediaview_title_close),
        ];
        let count = buttons.len() as f32;
        for (i, (button, icon)) in buttons.into_iter().enumerate() {
            let rect = Rect::from_min_size(
                Pos2::new(
                    viewport_rect.max.x - size.x * (count - i as f32),
                    viewport_rect.min.y,
                ),
                size,
            );
            let resp = ui.interact(rect, Id::unique(("mv_title", i)), Sense::click());
            if button == TitleButton::Close {
                let label = tg_lang::tr::lng_close();
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
            }
            paint_centered_style_icon(&ctx, &painter, icon, rect, colors);
            if !resp.clicked() {
                continue;
            }
            match button {
                TitleButton::Minimize => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                TitleButton::Maximize => {
                    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!fullscreen));
                }
                TitleButton::Close => {
                    self.close();
                    events.push(OverlayEvent::Closed);
                }
            }
        }
    }

    /// Header, sender name and date at the bottom-left (`OverlayWidget::paintFooterContent`).
    /// The date opens the message in its chat (`Over::Date` → `toMessage`).
    fn paint_footer(
        &mut self,
        ui: &mut Ui,
        footer: &FooterLayout,
        item: &MediaItem,
        backend: &dyn MediaBackend,
        events: &mut Vec<OverlayEvent>,
    ) {
        let colors = MediaColors::from_ctx(ui.ctx());
        let fg = colors.color_or("mediaviewControlFg", MEDIAVIEW_CONTROL_FG);
        let idle = with_opacity(fg, MAXIMIZED_ICON_OPACITY);
        let thick = font_id_from_style(st::mediaview_thick_font);
        let normal = font_id_from_style(st::mediaview_font);
        let painter = ui.painter().clone();

        let overview = self.overview_tab(item);
        let mut header_ink = idle;
        if let Some(tab) = overview {
            let id = Id::unique("mv_footer_header");
            let resp = ui.interact(footer.header_rect, id, Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, &footer.header));
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                header_ink = with_opacity(fg, control_opacity(true));
                let y = footer.header_rect.max.y - 1.0;
                let line = Stroke::new(1.0, header_ink);
                painter.hline(footer.header_rect.x_range(), y, line);
            }
            if resp.clicked() {
                self.close();
                events.push(OverlayEvent::ShowOverview {
                    peer_id: item.peer_id,
                    tab,
                });
                return;
            }
        }
        painter.with_clip_rect(footer.header_rect).text(
            footer.header_rect.min,
            Align2::LEFT_TOP,
            &footer.header,
            thick,
            header_ink,
        );
        if let Some(name_rect) = footer.name_rect {
            let name = ellipsize_single_line(ui, &item.sender_name, &normal, name_rect.width());
            let mut ink = idle;
            if let Some(sender) = backend.item_sender(item) {
                let id = Id::unique("mv_footer_name");
                let resp = ui.interact(name_rect, id, Sense::click());
                resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, &item.sender_name));
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    ink = with_opacity(fg, control_opacity(true));
                }
                if resp.clicked() {
                    events.push(OverlayEvent::OpenSender(sender));
                    self.close();
                    return;
                }
            }
            painter.with_clip_rect(name_rect).text(
                name_rect.min,
                Align2::LEFT_TOP,
                name,
                normal.clone(),
                ink,
            );
        }
        if let Some(separator) = footer.separator_rect {
            painter.text(
                separator.min,
                Align2::LEFT_TOP,
                FOOTER_SEPARATOR,
                normal.clone(),
                idle,
            );
        }

        // The photo of a profile is in no message.
        let sense = if item.msg_id == 0 {
            Sense::hover()
        } else {
            Sense::click()
        };
        let date_resp = ui.interact(footer.date_rect, Id::unique("mv_footer_date"), sense);
        date_resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, &item.date_text));
        let hovered = date_resp.hovered() && item.msg_id != 0;
        let date_fg = with_opacity(fg, control_opacity(hovered));
        let galley = painter.layout_no_wrap(item.date_text.clone(), normal, date_fg);
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            let baseline = galley
                .rows
                .first()
                .and_then(|row| row.row.glyphs.first())
                .map_or(galley.size().y, |g| g.pos.y);
            let y = footer.date_rect.min.y + baseline + 1.0;
            painter.line_segment(
                [
                    Pos2::new(footer.date_rect.min.x, y),
                    Pos2::new(footer.date_rect.max.x, y),
                ],
                Stroke::new(1.0, date_fg),
            );
        }
        painter.galley(footer.date_rect.min, galley, date_fg);
        if date_resp.clicked() && item.msg_id != 0 {
            backend.show_in_chat(item.peer_id, item.msg_id);
            events.push(OverlayEvent::ShowInChat {
                peer_id: item.peer_id,
                msg_id: item.msg_id,
            });
            self.close();
        }
    }

    /// Caption pill above the album strip / video controller / screen bottom
    /// (`OverlayWidget::refreshCaptionGeometry`, `paintCaptionContent`).
    #[allow(clippy::too_many_arguments)]
    fn paint_caption(
        &mut self,
        ui: &mut Ui,
        events: &mut Vec<OverlayEvent>,
        world_now_ms: i64,
        viewport_rect: Rect,
        caption: &TextWithEntities,
        caption_bottom: f32,
        max_text_w: f32,
        colors: &MediaColors<'_>,
    ) {
        let caption_bg = colors.color_or("mediaviewCaptionBg", MEDIAVIEW_CAPTION_BG);
        let caption_fg = colors.color_or("mediaviewCaptionFg", MEDIAVIEW_CAPTION_FG);
        let job = build_caption_layout_job(caption, max_text_w.max(1.0), &self.revealed_spoilers);
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let line_h = galley
            .rows
            .first()
            .map_or(galley.size().y, |row| row.height().max(1.0));
        // At most a quarter of the screen, whole lines only.
        let max_h = ((viewport_rect.height() / 4.0) / line_h).floor() * line_h;
        let text_size = Vec2::new(galley.size().x, galley.size().y.min(max_h.max(line_h)));
        let text_rect = Rect::from_min_size(
            Pos2::new(
                viewport_rect.center().x - text_size.x * 0.5,
                caption_bottom - text_size.y - MEDIAVIEW_CAPTION_PAD_Y,
            ),
            text_size,
        );
        let pill_rect =
            text_rect.expand2(Vec2::new(MEDIAVIEW_CAPTION_PAD_X, MEDIAVIEW_CAPTION_PAD_Y));

        let painter = ui.painter();
        painter.rect_filled(
            pill_rect,
            CornerRadius::same(MEDIAVIEW_CAPTION_RADIUS as u8),
            caption_bg,
        );
        painter
            .with_clip_rect(text_rect)
            .galley(text_rect.min, Arc::clone(&galley), caption_fg);

        #[cfg(test)]
        {
            self.caption_drawn = Some((text_rect, Arc::clone(&galley)));
        }

        let link_at = |pos: Pos2| {
            let cursor = galley.cursor_from_pos(pos - text_rect.min);
            // The cursor goes to the nearest end of the line: right of it there is no link.
            let row = galley.rows.iter().find(|row| {
                let rect = row.rect().translate(text_rect.min.to_vec2());
                rect.contains(pos)
            });
            row.and_then(|_| caption_link_at(caption, &self.revealed_spoilers, cursor.index.into()))
                .filter(|_| text_rect.contains(pos))
        };
        let hovered = ui
            .input(|i| i.pointer.hover_pos())
            .and_then(|pos| link_at(pos).map(|link| (pos, link)));
        if let Some((pos, link)) = hovered {
            let resp = ui.interact(
                Rect::from_center_size(pos, Vec2::splat(2.0)),
                Id::unique("mv_caption_link"),
                Sense::click(),
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if resp.clicked() {
                match link.kind {
                    EntityType::MediaTimestamp => {
                        if let Some(position_ms) = timestamp_ms(&link.target) {
                            self.seek_video(position_ms, world_now_ms);
                        }
                    }
                    kind => events.push(OverlayEvent::OpenLink {
                        target: link.target,
                        hidden: kind == EntityType::CustomUrl,
                    }),
                }
                return;
            }
        }

        // Clicking caption reveals any spoiler entities.
        let has_spoiler = caption
            .entities
            .iter()
            .any(|e| e.entity_type() == EntityType::Spoiler);
        if has_spoiler {
            let cap_resp = ui.interact(pill_rect, Id::unique("mv_caption_spoiler"), Sense::click());
            if cap_resp.clicked() {
                for (idx, ent) in caption.entities.iter().enumerate() {
                    if ent.entity_type() == EntityType::Spoiler {
                        self.revealed_spoilers.insert(idx);
                    }
                }
            }
        }
    }

    /// Bottom-right buttons (`OverlayWidget::updateControls` / `paintControls`): from the right
    /// More, Rotate, Save and Recognize in 46×54 px cells; a 36 px circle only under the mouse.
    #[allow(clippy::too_many_arguments)]
    fn paint_bottom_actions(
        &mut self,
        ui: &mut Ui,
        viewport_rect: Rect,
        item: &MediaItem,
        backend: &dyn MediaBackend,
        colors: &MediaColors<'_>,
        world_now_ms: i64,
        events: &mut Vec<OverlayEvent>,
    ) {
        let ctx = ui.ctx().clone();
        let painter = ui.painter().clone();
        let control_bg = colors.color_or("mediaviewControlBg", MEDIAVIEW_CONTROL_BG);
        let cell = Vec2::new(
            st::mediaview_icon_size.width.0 as f32,
            st::mediaview_icon_size.height.0 as f32,
        );
        let over_r = st::mediaview_icon_over.0 as f32 * 0.5;
        let nav_rect = |index: usize| {
            Rect::from_min_size(
                Pos2::new(
                    viewport_rect.max.x - cell.x * index as f32,
                    viewport_rect.max.y - cell.y,
                ),
                cell,
            )
        };
        let mut index = 1;
        let more_rect = nav_rect(index);
        index += 1;
        let rotate_rect = nav_rect(index);
        index += 1;
        let save_visible = item.allows_save;
        let save_rect = nav_rect(index);
        if save_visible {
            index += 1;
        }
        let recognize_visible = item.kind == MediaItemKind::Photo
            && self
                .ocr
                .result
                .as_ref()
                .is_some_and(|r| !r.lines.is_empty());
        let recognize_rect = nav_rect(index);

        let more_label = "More".to_owned();
        let save_label = tg_lang::tr::lng_mediaview_save_as();
        let recognize_label = strings::RECOGNIZE_TEXT_LABEL.to_owned();
        let buttons = [
            (
                BottomButton::More,
                true,
                more_rect,
                &st::mediaview_more,
                more_label,
            ),
            (
                BottomButton::Rotate,
                true,
                rotate_rect,
                &st::mediaview_rotate,
                strings::ROTATE_CW_90.to_owned(),
            ),
            (
                BottomButton::Save,
                save_visible,
                save_rect,
                &st::mediaview_save,
                save_label,
            ),
            (
                BottomButton::Recognize,
                recognize_visible,
                recognize_rect,
                &st::mediaview_recognize,
                recognize_label,
            ),
        ];
        let mut clicked = None;
        for (button, visible, rect, icon, label) in buttons {
            if !visible {
                continue;
            }
            let resp = ui.interact(rect, ui.scope_id().with(("mv_act", button)), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
            let hovered = resp.hovered()
                || (button == BottomButton::More && self.more_menu_open)
                || (button == BottomButton::Recognize && self.ocr.active);
            if hovered {
                painter.circle_filled(rect.center(), over_r, control_bg);
            }
            paint_centered_style_icon_alpha(
                &ctx,
                &painter,
                icon,
                rect,
                colors,
                control_opacity(hovered),
            );
            if resp.clicked() {
                clicked = Some(button);
            }
        }

        match clicked {
            Some(BottomButton::More) => {
                self.more_menu_open = !self.more_menu_open;
                self.menu_at = None;
            }
            Some(BottomButton::Rotate) => self.zoom.rotate_cw(),
            Some(BottomButton::Save) => self.trigger_save(item, backend, world_now_ms, events),
            Some(BottomButton::Recognize) => self.ocr.active = !self.ocr.active,
            None => {}
        }

        // ── More context menu (`OverlayWidget::fillContextMenuActions`) ──
        if self.more_menu_open {
            self.paint_more_menu(ui, more_rect, item, backend, colors, world_now_ms, events);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_more_menu(
        &mut self,
        ui: &mut Ui,
        anchor_rect: Rect,
        item: &MediaItem,
        backend: &dyn MediaBackend,
        colors: &MediaColors<'_>,
        world_now_ms: i64,
        events: &mut Vec<OverlayEvent>,
    ) {
        let menu_bg = colors.color_or("mediaviewMenuBg", MEDIAVIEW_MENU_BG);
        let menu_bg_over = colors.color_or("mediaviewMenuBgOver", MEDIAVIEW_MENU_BG_OVER);
        let menu_fg = colors.color_or("mediaviewMenuFg", MEDIAVIEW_MENU_FG);
        let copy_label = if matches!(self.content, ActiveContent::Video { .. }) {
            tg_lang::tr::lng_mediaview_copy_frame()
        } else {
            tg_lang::tr::lng_mediaview_copy()
        };
        let anchor_rect = self
            .menu_at
            .map_or(anchor_rect, |pos| Rect::from_min_size(pos, Vec2::ZERO));
        let mut entries: Vec<(&str, String, bool)> = vec![
            ("show_in_chat", tg_lang::tr::lng_context_to_msg(), false),
            ("rotate", strings::ROTATE_CW_90.to_owned(), false),
        ];
        // The photo of a profile is in no message.
        if item.msg_id == 0 {
            entries.remove(0);
        }
        if item.allows_save {
            if matches!(self.content, ActiveContent::Photo { .. }) {
                entries.push((
                    "recognize_text",
                    strings::RECOGNIZE_TEXT_LABEL.to_owned(),
                    false,
                ));
            }
            entries.push(("save_as", tg_lang::tr::lng_mediaview_save_as(), false));
            entries.push(("copy", copy_label, false));
            entries.push(("open_external", tg_lang::tr::lng_media_open_with(), false));
        }
        if matches!(
            item.kind,
            MediaItemKind::Photo
                | MediaItemKind::Video
                | MediaItemKind::Gif
                | MediaItemKind::RoundVideo
        ) && item.attached_stickers_media.is_some()
        {
            entries.push((
                "attached_stickers",
                tg_lang::tr::lng_context_attached_stickers(),
                false,
            ));
        }
        if item.allows_forward {
            entries.push(("forward", tg_lang::tr::lng_mediaview_forward(), false));
        }
        if item.allows_delete {
            entries.push(("delete", tg_lang::tr::lng_mediaview_delete(), true));
        }
        let overview = self.overview_tab(item);
        if let Some(tab) = overview {
            let label = if tab == SharedMediaTab::Files {
                tg_lang::tr::lng_mediaview_files_all()
            } else {
                tg_lang::tr::lng_mediaview_photos_all()
            };
            entries.push(("overview", label, false));
        }

        let menu_w = 210.0;
        let row_h = 32.0;
        let menu_h = entries.len() as f32 * row_h + 12.0;
        let menu_size = Vec2::new(menu_w, menu_h);
        let menu_rect = if self.menu_at.is_some() {
            // Beside the pointer, inside the window (`Ui::PopupMenu`).
            let room = ui.ctx().content_rect().shrink(4.0);
            let most = (room.max - menu_size).max(room.min);
            Rect::from_min_size(anchor_rect.min.clamp(room.min, most), menu_size)
        } else {
            let corner = Pos2::new(anchor_rect.max.x - menu_w, anchor_rect.min.y - menu_h - 8.0);
            Rect::from_min_size(corner, menu_size)
        };

        let painter = ui.painter();
        painter.rect_filled(menu_rect, CornerRadius::same(8), menu_bg);
        painter.rect_stroke(
            menu_rect,
            CornerRadius::same(8),
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 24)),
            egui::StrokeKind::Inside,
        );

        let mut chosen: Option<&str> = None;
        for (idx, (action_id, label, danger)) in entries.iter().enumerate() {
            let row = Rect::from_min_size(
                Pos2::new(
                    menu_rect.min.x + 6.0,
                    menu_rect.min.y + 6.0 + idx as f32 * row_h,
                ),
                Vec2::new(menu_w - 12.0, row_h),
            );
            let resp = ui.interact(
                row,
                ui.scope_id().with(("mv_menu_item", *action_id)),
                Sense::click(),
            );
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                painter.rect_filled(row, CornerRadius::same(5), menu_bg_over);
            }
            painter.text(
                Pos2::new(row.min.x + 12.0, row.center().y),
                Align2::LEFT_CENTER,
                label,
                font_id_from_style(st::mediaview_font),
                if *danger {
                    MEDIAVIEW_MENU_DANGER_FG
                } else {
                    menu_fg
                },
            );
            if resp.clicked() {
                chosen = Some(*action_id);
            }
        }

        if let Some(action_id) = chosen {
            self.more_menu_open = false;
            self.menu_at = None;
            match action_id {
                "overview" => {
                    if let Some(tab) = overview {
                        self.close();
                        events.push(OverlayEvent::ShowOverview {
                            peer_id: item.peer_id,
                            tab,
                        });
                    }
                }
                "show_in_chat" => {
                    backend.show_in_chat(item.peer_id, item.msg_id);
                    events.push(OverlayEvent::ShowInChat {
                        peer_id: item.peer_id,
                        msg_id: item.msg_id,
                    });
                    self.close();
                }
                "rotate" => {
                    self.zoom.rotate_cw();
                }
                "recognize_text" => {
                    let _ = self.recognize_current_photo(world_now_ms);
                }
                "save_as" => {
                    self.trigger_save(item, backend, world_now_ms, events);
                }
                "copy" => {
                    self.trigger_copy(item, backend, world_now_ms, events);
                }
                "open_external" => {
                    self.trigger_open_external(item, backend, world_now_ms, events);
                }
                "attached_stickers" => {
                    if let Some(media) = item.attached_stickers_media.clone() {
                        let media_label = if !item.file_name.is_empty() {
                            item.file_name.clone()
                        } else if item.kind.is_video_like() {
                            "Video".to_owned()
                        } else {
                            "Photo".to_owned()
                        };
                        events.push(OverlayEvent::AttachedStickers { media, media_label });
                        self.close();
                    }
                }
                "forward" => {
                    self.trigger_forward(item, backend, world_now_ms, events);
                }
                "delete" => {
                    // `OverlayWidget::deleteContext`: close, then `DeleteMessagesBox` in the window.
                    events.push(OverlayEvent::Delete(item.media_ref()));
                    self.close();
                }
                _ => {}
            }
        }
    }

    /// Returns the active decode/load error message when the viewer is in its error state.
    #[must_use]
    pub fn error_message(&self) -> Option<&str> {
        match &self.content {
            ActiveContent::Error(msg) => Some(msg.as_str()),
            _ => None,
        }
    }

    /// Triggers saving the currently displayed gallery item into `save_directory` using a
    /// sanitized, unique filename that cannot escape `save_directory` or overwrite existing files.
    pub fn save_current_item(
        &mut self,
        backend: &dyn MediaBackend,
        world_now_ms: i64,
        events: &mut Vec<OverlayEvent>,
    ) {
        if let Some(item) = self.gallery.current().cloned() {
            self.trigger_save(&item, backend, world_now_ms, events);
        }
    }

    /// Triggers "Open in External App" on the currently displayed gallery item, emitting
    /// [`OverlayEvent::ConfirmOpenExternal`] when the file type requires a launch warning.
    pub fn request_open_external_current(
        &mut self,
        backend: &dyn MediaBackend,
        world_now_ms: i64,
        events: &mut Vec<OverlayEvent>,
    ) {
        if let Some(item) = self.gallery.current().cloned() {
            self.trigger_open_external(&item, backend, world_now_ms, events);
        }
    }

    fn trigger_open_external(
        &mut self,
        item: &MediaItem,
        backend: &dyn MediaBackend,
        world_now_ms: i64,
        events: &mut Vec<OverlayEvent>,
    ) {
        if !item.allows_save {
            return;
        }
        let safe_name = tg_platform::file_safety::sanitize_filename(&item.file_name);
        let ext = tg_media::document::file_extension(&safe_name);
        let needs_warning = ext.is_empty()
            || tg_media::document::is_ip_revealing_filename(&safe_name)
            || matches!(
                tg_media::document::detect_name_type(&safe_name),
                tg_media::document::NameType::Executable | tg_media::document::NameType::Unknown
            );
        if needs_warning {
            events.push(OverlayEvent::ConfirmOpenExternal {
                item: item.media_ref(),
                file_name: safe_name,
            });
            return;
        }
        let target = FileTarget::Open { confirmed: false };
        if let Some(done) = backend.start_file_transfer(item.media_ref(), target) {
            events.extend(self.file_done(&done, world_now_ms));
        }
    }

    /// Tells in the viewer how a file it saved or opened ended, when it is open.
    pub fn file_done(
        &mut self,
        done: &FinishedTransfer,
        world_now_ms: i64,
    ) -> Option<OverlayEvent> {
        let TransferKind::File { item, target } = &done.kind else {
            return None;
        };
        let saves = !matches!(target, FileTarget::Open { .. });
        match &done.result {
            Ok(path) => {
                let toast = if saves {
                    let downloads = tg_lang::tr::lng_mediaview_downloads();
                    let shown = self.gallery.current().filter(|shown| shown.id == item.id);
                    if shown.is_some_and(|shown| shown.kind.is_video_like()) {
                        tg_lang::tr::lng_mediaview_video_saved_to(&downloads)
                    } else {
                        tg_lang::tr::lng_mediaview_saved_to(&downloads)
                    }
                } else {
                    strings::OPENED_IN_EXTERNAL_APP.to_owned()
                };
                self.show_toast(toast, world_now_ms);
                let path = path.clone().unwrap_or_default();
                Some(if saves {
                    OverlayEvent::Saved(path)
                } else {
                    OverlayEvent::OpenExternal(path)
                })
            }
            Err(
                TransferError::Refused(err)
                | TransferError::NotWritten(err)
                | TransferError::Broken(err),
            ) => {
                let toast = if saves {
                    tg_app_core::user_error::in_plain_words(&format!(
                        "{}: {err}",
                        strings::SAVE_FAILED_PREFIX
                    ))
                } else {
                    tg_app_core::user_error::in_plain_words(&format!(
                        "The file could not be opened: {err}"
                    ))
                };
                self.show_toast(toast, world_now_ms);
                None
            }
        }
    }

    fn trigger_save(
        &mut self,
        item: &MediaItem,
        backend: &dyn MediaBackend,
        world_now_ms: i64,
        events: &mut Vec<OverlayEvent>,
    ) {
        if !item.allows_save {
            return;
        }
        if self.ask_save_path {
            events.push(OverlayEvent::SaveAs {
                item: item.media_ref(),
                file_name: tg_platform::file_safety::sanitize_filename(&item.file_name),
            });
            return;
        }
        let dest = match tg_platform::file_safety::resolve_safe_path_in_dir(
            &self.save_directory,
            &item.file_name,
        ) {
            Ok(p) => p,
            Err(err) => {
                self.show_toast(
                    tg_app_core::user_error::in_plain_words(&format!(
                        "{}: {err}",
                        strings::SAVE_FAILED_PREFIX
                    )),
                    world_now_ms,
                );
                return;
            }
        };
        let target = FileTarget::Save(dest);
        if let Some(done) = backend.start_file_transfer(item.media_ref(), target) {
            events.extend(self.file_done(&done, world_now_ms));
        }
    }

    fn trigger_copy(
        &mut self,
        item: &MediaItem,
        backend: &dyn MediaBackend,
        world_now_ms: i64,
        events: &mut Vec<OverlayEvent>,
    ) {
        if !item.allows_save || self.copying.is_some() {
            return;
        }
        let picture = match &self.content {
            ActiveContent::Photo { base_image, .. } => {
                Some(transformed(base_image, item.rotation_degrees))
            }
            // `transformedShownContent`: the frame as it is shown, turned and mirrored.
            ActiveContent::Video { player, .. } => player
                .current_video_frame_shared()
                .and_then(|frame| {
                    let zoom = &self.zoom;
                    frame_color_image(&frame, zoom.rotation, zoom.flip_h, zoom.flip_v)
                })
                .and_then(|frame| {
                    let [width, height] = frame.size;
                    let pixels = frame
                        .pixels
                        .iter()
                        .flat_map(|pixel| pixel.to_srgba_unmultiplied())
                        .collect();
                    image::RgbaImage::from_raw(width as u32, height as u32, pixels)
                }),
            _ => None,
        };
        let Some(picture) = picture else {
            return;
        };
        let (item_ref, id) = (item.media_ref(), item.id);
        let copy = move |backend: &dyn MediaBackend| {
            backend
                .copy_picture(item_ref, &picture)
                .map(|()| id)
                .map_err(|err| format!("{err:#}"))
        };
        let Some(shared) = backend.shared() else {
            let copied = copy(backend);
            if copied.is_ok() {
                events.push(OverlayEvent::Copied(id));
            }
            self.copied(copied, world_now_ms);
            return;
        };
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("tg-viewer-copy".to_owned())
            .spawn(move || {
                let _ = tx.send(copy(shared.as_ref()));
            });
        if spawned.is_ok() {
            self.copying = Some(rx);
        }
    }

    /// Tells how the copying ended.
    fn copied(&mut self, copied: Result<MediaItemId, String>, world_now_ms: i64) {
        match copied {
            Ok(_) => self.show_toast(strings::COPIED_TO_CLIPBOARD, world_now_ms),
            Err(err) => {
                tracing::warn!(%err, "could not copy the picture");
                if let Some(text) = tg_app_core::user_error::open_media(&err).into_text() {
                    self.show_toast(text, world_now_ms);
                }
            }
        }
    }

    fn trigger_forward(
        &mut self,
        item: &MediaItem,
        _backend: &dyn MediaBackend,
        _world_now_ms: i64,
        events: &mut Vec<OverlayEvent>,
    ) {
        if item.allows_forward {
            events.push(OverlayEvent::Forward(item.media_ref()));
        }
    }

    /// Paints recognized OCR line boxes, drag selection highlights, and a floating Copy Text pill.
    /// Returns `true` if pointer input on the photo was consumed by OCR text selection.
    fn paint_and_handle_ocr_overlay(
        &mut self,
        ui: &mut Ui,
        viewport_rect: Rect,
        content_rect: Rect,
        colors: &MediaColors<'_>,
        world_now_ms: i64,
    ) -> bool {
        let Some(result) = self.ocr.result.clone() else {
            return false;
        };
        let coord_size = Vec2::new(
            result.coordinate_width.max(1) as f32,
            result.coordinate_height.max(1) as f32,
        );
        let rot = self.zoom.rotation;
        let fh = self.zoom.flip_h;
        let fv = self.zoom.flip_v;
        let painter = ui.painter();

        // Subtle outlines around all recognized text lines.
        let line_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 28);
        let line_stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(120, 195, 255, 110));
        for line in &result.lines {
            let screen = image_rect_to_screen(line.rect, coord_size, content_rect, rot, fh, fv);
            painter.rect_filled(screen, CornerRadius::same(3), line_fill);
            painter.rect_stroke(
                screen,
                CornerRadius::same(3),
                line_stroke,
                egui::StrokeKind::Inside,
            );
        }

        // Handle drag selection inside `content_rect`.
        let mut consumed = false;
        let ocr_resp = ui.interact(
            content_rect,
            Id::unique("mv_ocr_select_layer"),
            Sense::click_and_drag(),
        );
        if let Some(hover) = ocr_resp.hover_pos()
            && OcrSelection::position_at(&result, hover, content_rect, rot, fh, fv, false).is_some()
        {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
        if ocr_resp.drag_started()
            && let Some(pos) = ocr_resp.interact_pointer_pos()
            && let Some(anchor) =
                OcrSelection::position_at(&result, pos, content_rect, rot, fh, fv, false)
        {
            self.ocr.selection.start(anchor);
            consumed = true;
        }
        if ocr_resp.dragged()
            && self.ocr.selection.is_selecting()
            && let Some(pos) = ocr_resp.interact_pointer_pos()
        {
            if let Some(focus) =
                OcrSelection::position_at(&result, pos, content_rect, rot, fh, fv, true)
            {
                self.ocr.selection.update_focus(focus);
            }
            ui.ctx().set_cursor_icon(CursorIcon::Text);
            consumed = true;
        }
        if ocr_resp.drag_stopped() && self.ocr.selection.is_selecting() {
            self.ocr.selection.finish();
            consumed = true;
        }
        if ocr_resp.clicked()
            && let Some(pos) = ocr_resp.interact_pointer_pos()
            && OcrSelection::position_at(&result, pos, content_rect, rot, fh, fv, false).is_none()
        {
            self.ocr.selection.clear();
            consumed = true;
        }

        // Paint selected character spans.
        let sel_fill = Color32::from_rgba_unmultiplied(64, 167, 227, 115);
        for span in self.ocr.selection.spans(&result) {
            if let Some(img_rect) = OcrSelection::span_image_rect(&result, span) {
                let screen = image_rect_to_screen(img_rect, coord_size, content_rect, rot, fh, fv);
                painter.rect_filled(screen, CornerRadius::same(2), sel_fill);
            }
        }

        // Floating OCR action pill (Select All / Copy Text / Done).
        let pill_rect = Rect::from_center_size(
            Pos2::new(viewport_rect.center().x, viewport_rect.min.y + 78.0),
            Vec2::new(260.0, 32.0),
        );
        let control_bg = colors.color_or("mediaviewControlBg", MEDIAVIEW_CONTROL_BG);
        let control_fg = colors.color_or("mediaviewControlFg", MEDIAVIEW_CONTROL_FG);
        painter.rect_filled(pill_rect, CornerRadius::same(16), control_bg);

        let select_all_rect = Rect::from_min_size(pill_rect.min, Vec2::new(92.0, 32.0));
        let copy_rect = Rect::from_min_size(
            Pos2::new(select_all_rect.max.x, pill_rect.min.y),
            Vec2::new(108.0, 32.0),
        );
        let done_rect = Rect::from_min_size(
            Pos2::new(copy_rect.max.x, pill_rect.min.y),
            Vec2::new(60.0, 32.0),
        );

        let sa_resp = ui.interact(
            select_all_rect,
            Id::unique("mv_ocr_select_all"),
            Sense::click(),
        );
        let cp_resp = ui.interact(copy_rect, Id::unique("mv_ocr_copy"), Sense::click());
        let dn_resp = ui.interact(done_rect, Id::unique("mv_ocr_done"), Sense::click());

        painter.text(
            select_all_rect.center(),
            Align2::CENTER_CENTER,
            strings::SELECT_ALL_OCR_TEXT_LABEL,
            font_id_from_style(st::mediaview_font),
            control_fg,
        );
        painter.text(
            copy_rect.center(),
            Align2::CENTER_CENTER,
            strings::COPY_RECOGNIZED_TEXT_LABEL,
            font_id_from_style(st::mediaview_thick_font),
            MEDIAVIEW_TEXT_LINK_FG,
        );
        painter.text(
            done_rect.center(),
            Align2::CENTER_CENTER,
            tg_lang::tr::lng_close(),
            font_id_from_style(st::mediaview_font),
            control_fg,
        );

        if sa_resp.clicked() {
            self.ocr.selection.select_all(&result);
            consumed = true;
        }
        if cp_resp.clicked() {
            let text = self
                .ocr
                .copyable_text()
                .unwrap_or_else(|| recognized_text_in_reading_order(&result));
            if !text.is_empty() {
                ui.ctx().copy_text(text);
                self.show_toast(strings::OCR_TEXT_COPIED_TOAST, world_now_ms);
            }
            consumed = true;
        }
        if dn_resp.clicked() {
            self.ocr.active = false;
            self.ocr.selection.clear();
            consumed = true;
        }

        consumed
    }
}

/// Applies clockwise rotation (`0/90/180/270`) and optional horizontal/vertical flip to a `DynamicImage`.
pub use tg_app_core::core_types::misc::transform_dynamic_image;

/// A link in a caption.
struct CaptionLink {
    kind: EntityType,
    target: String,
}

/// The link at a character of the caption.
fn caption_link_at(
    caption: &TextWithEntities,
    revealed_spoilers: &HashSet<usize>,
    character: usize,
) -> Option<CaptionLink> {
    let at = caption
        .text
        .char_indices()
        .nth(character)
        .map_or(caption.text.len(), |(at, _)| at);
    let text = tg_ui::text::RichText::from_text_with_entities(caption);
    let link = text.spans.iter().find(|span| {
        span.start <= at
            && at < span.end
            && matches!(span.kind, tg_ui::text::TextEntityKind::Link(_))
    })?;
    let tg_ui::text::TextEntityKind::Link(target) = &link.kind else {
        return None;
    };
    let range_of = |entity: &tg_text::EntityInText| {
        utf16_range_to_utf8(
            &caption.text,
            usize::try_from(entity.offset()).ok()?,
            usize::try_from(entity.length()).ok()?,
        )
    };
    // The first click on a spoiler shows what is under it.
    let covered = caption.entities.iter().enumerate().any(|(index, entity)| {
        entity.entity_type() == EntityType::Spoiler
            && !revealed_spoilers.contains(&index)
            && range_of(entity).is_some_and(|range| range.contains(&at))
    });
    if covered {
        return None;
    }
    let kind = caption.entities.iter().find_map(|entity| {
        let range = range_of(entity)?;
        let same = range.start == link.start && range.end == link.end;
        (same && is_caption_link(entity.entity_type())).then(|| entity.entity_type())
    })?;
    let target = match kind {
        EntityType::Url if !target.contains("://") => format!("https://{target}"),
        EntityType::Mention => {
            format!("tg://resolve?domain={}", target.trim_start_matches('@'))
        }
        _ => target.clone(),
    };
    Some(CaptionLink { kind, target })
}

const fn is_caption_link(kind: EntityType) -> bool {
    matches!(
        kind,
        EntityType::Url
            | EntityType::CustomUrl
            | EntityType::Mention
            | EntityType::MentionName
            | EntityType::Hashtag
            | EntityType::Cashtag
            | EntityType::BotCommand
            | EntityType::Email
            | EntityType::Phone
            | EntityType::MediaTimestamp
    )
}

/// `"1:02:03"` in milliseconds.
fn timestamp_ms(text: &str) -> Option<i64> {
    text.split(':')
        .try_fold(0_i64, |sum, part| {
            Some(sum.checked_mul(60)? + part.trim().parse::<i64>().ok()?)
        })
        .and_then(|seconds| seconds.checked_mul(1_000))
}

/// Builds a rich-styled `egui::text::LayoutJob` for a `tg_text::TextWithEntities` caption.
#[must_use]
pub fn build_caption_layout_job(
    caption: &TextWithEntities,
    wrap_width: f32,
    revealed_spoilers: &HashSet<usize>,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width.max(80.0);

    let text = &caption.text;
    if text.is_empty() {
        return job;
    }

    // Collect UTF-8 split boundaries from all valid entity ranges.
    let mut cuts = vec![0usize, text.len()];
    let mut resolved: Vec<(usize, usize, usize, EntityType)> = Vec::new();
    for (idx, ent) in caption.entities.iter().enumerate() {
        if ent.offset() < 0 || ent.length() <= 0 {
            continue;
        }
        if let Some(range) = utf16_range_to_utf8(text, ent.offset() as usize, ent.length() as usize)
            && range.start < range.end
            && range.end <= text.len()
        {
            cuts.push(range.start);
            cuts.push(range.end);
            resolved.push((idx, range.start, range.end, ent.entity_type()));
        }
    }
    cuts.sort_unstable();
    cuts.dedup();

    for window in cuts.windows(2) {
        let start = window[0];
        let end = window[1];
        if start >= end {
            continue;
        }
        let mut is_bold = false;
        let mut is_italic = false;
        let mut is_underline = false;
        let mut is_strike = false;
        let mut is_mono = false;
        let mut is_link = false;
        let mut hidden_spoiler = false;

        for &(ent_idx, s, e, kind) in &resolved {
            if s <= start && end <= e {
                match kind {
                    EntityType::Bold => is_bold = true,
                    EntityType::Italic => is_italic = true,
                    EntityType::Underline => is_underline = true,
                    EntityType::StrikeOut => is_strike = true,
                    EntityType::Code | EntityType::Pre => is_mono = true,
                    EntityType::Url
                    | EntityType::CustomUrl
                    | EntityType::Mention
                    | EntityType::MentionName
                    | EntityType::Hashtag
                    | EntityType::Cashtag
                    | EntityType::BotCommand
                    | EntityType::Email
                    | EntityType::Phone
                    | EntityType::MediaTimestamp => is_link = true,
                    EntityType::Spoiler if !revealed_spoilers.contains(&ent_idx) => {
                        hidden_spoiler = true;
                    }
                    _ => {}
                }
            }
        }

        let color = if hidden_spoiler {
            Color32::TRANSPARENT
        } else if is_link {
            MEDIAVIEW_TEXT_LINK_FG
        } else {
            MEDIAVIEW_CAPTION_FG
        };
        let mut fmt = TextFormat {
            font_id: FontId::new(
                if is_bold { 13.8 } else { 13.0 },
                if is_mono {
                    FontFamily::Monospace
                } else {
                    FontFamily::Proportional
                },
            ),
            color,
            italics: is_italic,
            underline: if is_underline || is_link {
                Stroke::new(1.0, color)
            } else {
                Stroke::NONE
            },
            strikethrough: if is_strike {
                Stroke::new(1.0, color)
            } else {
                Stroke::NONE
            },
            background: if hidden_spoiler {
                Color32::from_rgba_unmultiplied(255, 255, 255, 48)
            } else if is_mono {
                Color32::from_rgba_unmultiplied(255, 255, 255, 24)
            } else {
                Color32::TRANSPARENT
            },
            ..TextFormat::default()
        };
        if is_bold && !hidden_spoiler {
            fmt.color = if is_link {
                MEDIAVIEW_TEXT_LINK_FG
            } else {
                Color32::WHITE
            };
        }

        let slice = &text[start..end];
        job.append(slice, 0.0, fmt);
    }
    job
}

/// `Ui::kQBullet` between the sender name and the date in the footer.
const FOOTER_SEPARATOR: &str = "\u{2022}";

/// `OverlayWidget::controlOpacity`: full under the mouse, `kMaximizedIconOpacity` otherwise.
fn control_opacity(hovered: bool) -> f32 {
    if hovered { 1.0 } else { MAXIMIZED_ICON_OPACITY }
}

/// Top-right window buttons of the viewer (`mediaviewTitle`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TitleButton {
    Minimize,
    Maximize,
    Close,
}

/// Bottom-right buttons of the viewer (`Over::More`, `Rotate`, `Save`, `Recognize`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum BottomButton {
    More,
    Rotate,
    Save,
    Recognize,
}

/// Bottom-left footer geometry (`OverlayWidget::updateControls` / `updateHeader`): the header
/// at `mediaviewHeaderTop` from the bottom, "name • date" at `mediaviewTextTop`.
#[derive(Debug, Clone, PartialEq)]
struct FooterLayout {
    header: String,
    header_rect: Rect,
    name_rect: Option<Rect>,
    separator_rect: Option<Rect>,
    date_rect: Rect,
}

impl FooterLayout {
    fn compute(ui: &Ui, viewport_rect: Rect, header: &str, item: &MediaItem) -> Self {
        let thick = font_id_from_style(st::mediaview_thick_font);
        let normal = font_id_from_style(st::mediaview_font);
        let width = |text: &str, font: &FontId| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
                .size()
        };
        let left = viewport_rect.min.x + st::mediaview_text_left.0 as f32;
        let third = viewport_rect.width() / 3.0;
        let header_size = width(header, &thick);
        let (header, header_w) = if header_size.x > third {
            (ellipsize_middle(ui, header, &thick, third), third)
        } else {
            (header.to_owned(), header_size.x)
        };
        let header_rect = Rect::from_min_size(
            Pos2::new(
                left,
                viewport_rect.max.y - st::mediaview_header_top.0 as f32,
            ),
            Vec2::new(header_w, header_size.y),
        );
        let text_top = viewport_rect.max.y - st::mediaview_text_top.0 as f32;
        let skip_half = st::mediaview_text_skip_half.0 as f32;
        let date_size = width(&item.date_text, &normal);
        let (name_rect, separator_rect, date_left) = if item.sender_name.is_empty() {
            (None, None, left)
        } else {
            let name_size = width(&item.sender_name, &normal);
            let name_rect = Rect::from_min_size(
                Pos2::new(left, text_top),
                Vec2::new(name_size.x.min(third), name_size.y),
            );
            let separator_size = width(FOOTER_SEPARATOR, &normal);
            let separator_rect = Rect::from_min_size(
                Pos2::new(name_rect.max.x + skip_half, text_top),
                separator_size,
            );
            (
                Some(name_rect),
                Some(separator_rect),
                separator_rect.max.x + skip_half,
            )
        };
        Self {
            header,
            header_rect,
            name_rect,
            separator_rect,
            date_rect: Rect::from_min_size(Pos2::new(date_left, text_top), date_size),
        }
    }

    /// Right edge of the widest footer line (`resizeCenteredControls` `bottomSkip`).
    fn right(&self) -> f32 {
        self.date_rect.max.x.max(self.header_rect.max.x)
    }
}

/// Elides `text` in the middle to fit `max_width` (`Qt::ElideMiddle` in `updateHeader`).
fn ellipsize_middle(ui: &Ui, text: &str, font: &FontId, max_width: f32) -> String {
    tg_ui::elide::elide_middle_by(text, |s| {
        tg_ui::elide::fits_width(ui.painter(), s, font, max_width)
    })
}

fn ellipsize_single_line(ui: &Ui, text: &str, font: &FontId, max_width: f32) -> String {
    tg_ui::elide::elide_end(ui.painter(), text, font, max_width)
}

#[cfg(test)]
#[path = "tests_uip_f.rs"]
#[cfg(test)]
mod tests_uip_f;

#[cfg(test)]
#[path = "tests_disappearing.rs"]
#[cfg(test)]
mod tests_disappearing;

#[cfg(test)]
#[path = "tests_wp74i_album_strip.rs"]
#[cfg(test)]
mod tests_wp74i_album_strip;

#[cfg(test)]
#[path = "tests_uip4_e.rs"]
#[cfg(test)]
mod tests_uip4_e;

#[cfg(test)]
#[path = "tests_saved_volume.rs"]
#[cfg(test)]
mod tests_saved_volume;

#[cfg(test)]
#[path = "tests_viewer_loading.rs"]
#[cfg(test)]
mod tests_viewer_loading;
