//! The ways files come into a chat: the system's file dialog, drag and drop, and the clipboard.
//!
//! Nothing here waits on the window's thread: the dialog, the clipboard and the first look at the files run
//! on threads of their own, and what they bring is picked up by a later frame.
//!
//! Port origin: `HistoryWidget::chooseAttach`, `confirmSendingFiles`, `canSendFiles`
//! (`history/history_widget.cpp`), `DragArea` (`history/history_drag_area.cpp`),
//! `Storage::ComputeMimeDataState` (`storage/storage_media_prepare.cpp`), `FileDialog::GetOpenPaths`
//! (`core/file_utilities.cpp`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use egui::{Align2, Color32, CornerRadius, Event, Key, Pos2, Rect, Stroke, Ui, Vec2};
use tg_app_core::core_types::platform_call::{PlatformCall, PlatformCallState};
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::stand_in::types::PeerId;
use tg_chat::media_prepare::{DraggedFileEntry, MimeDataState, compute_mime_data_state};
use tg_ui::tg_style::st;

use crate::history::attach_files::{ListedFiles, RefusedFile, list_files};
use crate::history::theme::HistoryColors;

/// How long typed keys wait for the clipboard before they go on without it.
const CLIPBOARD_LIMIT: f64 = 3.0;

/// While files are dragged the pointer is asked for this often: the system sends no moves then.
const DRAG_FRAME: Duration = Duration::from_millis(30);

/// Files with a picture in them, as the system's dialog and clipboard give them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardFiles {
    /// Files copied in a file manager.
    pub paths: Vec<PathBuf>,
    /// A picture without a file, for example a screenshot: PNG.
    pub picture: Option<Arc<Vec<u8>>>,
}

/// The system behind the ways in. All but [`Self::pointer`] may block and run on a thread of their own.
pub trait FileSources: Send + Sync + std::fmt::Debug {
    /// Opens the file dialog for several files, `media_only` with the filter for photos and videos.
    /// Empty when it was cancelled.
    fn pick(&self, media_only: bool) -> Vec<PathBuf>;

    /// Opens the file dialog for one file (`FileDialog::GetOpenPath`).
    fn pick_one(&self) -> Option<PathBuf> {
        self.pick(false).into_iter().next()
    }

    /// Files or a picture in the clipboard.
    fn clipboard(&self) -> ClipboardFiles;

    /// Where the pointer is on the screen, in pixels; `None` if the system does not tell.
    fn pointer(&self) -> Option<(f64, f64)>;
}

/// Opens the system's file dialog and waits for it (`FileDialog::GetOpenPaths`). Runs on a thread of its
/// own: on Windows the dialog enters a single-threaded apartment there, on Linux the portal is asked.
/// `parent` is the window (`HWND`) the dialog stays in front of.
#[must_use]
pub fn pick_files(media_only: bool, parent: Option<std::num::NonZeroIsize>) -> Vec<PathBuf> {
    const IMAGES: &[&str] = &[
        "jpg", "jpeg", "png", "webp", "gif", "bmp", "ico", "tif", "tiff", "heic", "heif", "avif",
        "jxl", "svg",
    ];
    const VIDEOS: &[&str] = &["mp4", "mov", "m4v", "webm"];
    // The portal compares names as they are written, and cameras write `IMG_1.JPG`.
    let both_cases = |lists: &[&[&str]]| -> Vec<String> {
        let names = lists.concat();
        let upper = names.iter().map(|name| name.to_uppercase());
        let upper: Vec<String> = upper.filter(|_| cfg!(not(windows))).collect();
        names
            .iter()
            .map(|&name| name.to_owned())
            .chain(upper)
            .collect()
    };
    let dialog = in_front_of(parent).set_title(tg_lang::tr::lng_choose_files());
    let dialog = if media_only {
        dialog
            .add_filter("Image and Video Files", &both_cases(&[IMAGES, VIDEOS]))
            .add_filter("All files", &["*"])
    } else {
        dialog
            .add_filter("All files", &["*"])
            .add_filter("Image files", &both_cases(&[IMAGES]))
    };
    dialog.pick_files().unwrap_or_default()
}

/// The same for one file (`FileDialog::GetOpenPath`).
#[must_use]
pub fn pick_file(parent: Option<std::num::NonZeroIsize>) -> Option<PathBuf> {
    in_front_of(parent)
        .set_title(tg_lang::tr::lng_choose_file())
        .pick_file()
}

/// A dialog without a parent can get behind the window, and the attach button opens no second one.
#[cfg(windows)]
fn in_front_of(parent: Option<std::num::NonZeroIsize>) -> rfd::FileDialog {
    use raw_window_handle::{
        DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, Win32WindowHandle,
        WindowHandle,
    };
    struct Parent(std::num::NonZeroIsize);
    impl HasWindowHandle for Parent {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let window = Win32WindowHandle::new(self.0);
            // SAFETY: the handle is only passed on to the system, which refuses a window that is gone.
            Ok(unsafe { WindowHandle::borrow_raw(window.into()) })
        }
    }
    impl HasDisplayHandle for Parent {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::windows())
        }
    }
    let dialog = rfd::FileDialog::new();
    match parent {
        Some(window) => dialog.set_parent(&Parent(window)),
        None => dialog,
    }
}

#[cfg(not(windows))]
fn in_front_of(_parent: Option<std::num::NonZeroIsize>) -> rfd::FileDialog {
    rfd::FileDialog::new()
}

/// Where files go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilePlace {
    /// The chat.
    pub peer_id: PeerId,
    /// Topic, comments or direct messages in it; `None` for the chat itself.
    pub thread: Option<ThreadKey>,
    /// The scheduled messages.
    pub scheduled: bool,
}

impl FilePlace {
    /// The place a field belongs to.
    #[must_use]
    pub const fn of(place: tg_app_core::history::backend::SendPlace) -> Self {
        Self {
            peer_id: place.thread.peer_id(),
            thread: place.thread_key(),
            scheduled: place.scheduled,
        }
    }

    /// The place as a field has it.
    #[must_use]
    pub fn send_place(self) -> tg_app_core::history::backend::SendPlace {
        tg_app_core::history::backend::SendPlace {
            thread: self.thread.unwrap_or(ThreadKey::Main(self.peer_id)),
            scheduled: self.scheduled,
        }
    }

    /// The chat the messages of this place are in: the discussion group for comments.
    #[must_use]
    pub fn messages_in(self, backend: &dyn super::backend::HistoryBackend) -> PeerId {
        backend
            .place_peer(self.send_place())
            .unwrap_or(self.peer_id)
    }

    /// Comments, notes and direct messages go out at once (`ChatWidget::sendMenuDetails`).
    #[must_use]
    pub const fn never_later(self) -> bool {
        matches!(
            self.thread,
            Some(ThreadKey::Replies { .. } | ThreadKey::SavedSublist { .. })
        )
    }

    /// The chat itself.
    #[must_use]
    pub const fn chat(peer_id: PeerId) -> Self {
        Self {
            peer_id,
            thread: None,
            scheduled: false,
        }
    }
}

/// Files that came in for a place.
#[derive(Debug, Clone, Default)]
pub struct Arrived {
    /// Files on the disk.
    pub files: ListedFiles,
    /// A picture without a file: PNG.
    pub picture: Option<Arc<Vec<u8>>>,
    /// Photos and videos as such (`true`) or as files, if that was chosen with the way in
    /// (`overrideSendImagesAsPhotos`).
    pub as_photos: Option<bool>,
    /// Text that was in the clipboard next to the picture; it goes into the field if the box is closed.
    pub text_on_cancel: String,
    /// The file of the open box (its path) that the first of `files` takes the place of.
    pub replaces: Option<String>,
}

/// What was chosen together with the files.
#[derive(Debug, Clone, Default)]
struct Wish {
    as_photos: Option<bool>,
    replaces: Option<String>,
}

impl Wish {
    fn way(as_photos: Option<bool>) -> Self {
        Self {
            as_photos,
            replaces: None,
        }
    }
}

#[derive(Debug)]
enum Coming {
    /// The dialog is open.
    Dialog(Wish, PlatformCall<Vec<PathBuf>>),
    /// The clipboard is still asked, and another place is on screen already.
    Clipboard(PlatformCall<ClipboardFiles>),
    /// The files are looked at.
    Files(Wish, PlatformCall<ListedFiles>),
    /// Nothing more to wait for; the place is not on screen.
    Ready(Box<Arrived>),
}

/// Ctrl+V: the clipboard is asked for files and pictures first, and the keys typed meanwhile wait.
#[derive(Debug, Default)]
struct Paste {
    asked: Option<(PlatformCall<ClipboardFiles>, f64, FilePlace)>,
    /// Files or a picture were there: the keys wait on for the box that opens for this place.
    opening: Option<(FilePlace, f64)>,
    /// Events for the text field, the paste first unless there was none.
    held: Vec<Event>,
    /// Ctrl was down since V came up last, V was not seen going down: egui took Ctrl+V and found no text.
    command_seen: bool,
    v_down: bool,
}

#[derive(Debug, Default)]
struct Drag {
    paths: Vec<PathBuf>,
    kind: Option<PlatformCall<MimeDataState>>,
    state: Option<MimeDataState>,
}

/// The ways in of one window.
#[derive(Debug, Default)]
pub struct FileEntry {
    sources: Option<Arc<dyn FileSources>>,
    coming: Vec<(FilePlace, Coming)>,
    paste: Paste,
    drag: Drag,
}

impl Default for EntryFrame {
    fn default() -> Self {
        Self {
            place: None,
            rect: Rect::NOTHING,
            field_active: false,
            is_premium: false,
            box_open: false,
            box_ready: false,
        }
    }
}

/// What a frame offers the ways in.
#[derive(Debug, Clone, Copy)]
pub struct EntryFrame {
    /// Where files would go now; `None` when nothing can be written.
    pub place: Option<FilePlace>,
    /// The part of the window that takes files.
    pub rect: Rect,
    /// The field for text has the focus, or nothing has: Ctrl+V is meant for it.
    pub field_active: bool,
    /// Files up to 4 GB.
    pub is_premium: bool,
    /// The box is open: dropped files are added to it.
    pub box_open: bool,
    /// The box is on screen and takes the keys.
    pub box_ready: bool,
}

impl FileEntry {
    /// Connects the ways in to the system. Without it (demo mode) there are none.
    pub fn set_sources(&mut self, sources: Option<Arc<dyn FileSources>>) {
        self.sources = sources;
    }

    /// Whether files can come in at all.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.sources.is_some()
    }

    /// Whether the file dialog is open.
    #[must_use]
    pub fn dialog_open(&self) -> bool {
        self.coming
            .iter()
            .any(|(_, coming)| matches!(coming, Coming::Dialog(..)))
    }

    /// Opens the file dialog, one at a time.
    pub fn open_dialog(&mut self, place: FilePlace, as_photos: Option<bool>, ctx: &egui::Context) {
        let Some(sources) = self.sources.clone().filter(|_| !self.dialog_open()) else {
            return;
        };
        let media_only = as_photos == Some(true);
        let call = PlatformCall::spawn("file-dialog", Some(ctx.clone()), move || {
            sources.pick(media_only)
        });
        self.coming
            .push((place, Coming::Dialog(Wish::way(as_photos), call)));
    }

    /// Opens the file dialog for one file that takes the place of the one at `path` in the box.
    pub fn open_replace(&mut self, place: FilePlace, path: String, ctx: &egui::Context) {
        let Some(sources) = self.sources.clone().filter(|_| !self.dialog_open()) else {
            return;
        };
        let call = PlatformCall::spawn("file-dialog", Some(ctx.clone()), move || {
            sources.pick_one().into_iter().collect()
        });
        let wish = Wish {
            replaces: Some(path),
            ..Wish::default()
        };
        self.coming.push((place, Coming::Dialog(wish, call)));
    }

    /// Takes this frame's drops and pastes. Call before the text fields are shown.
    pub fn begin_frame(&mut self, ctx: &egui::Context, frame: EntryFrame) {
        if self.sources.is_none() {
            return;
        }
        self.track_drag(ctx, frame);
        self.track_paste(ctx, frame);
        self.go_on(ctx, frame.is_premium);
    }

    /// A picture that was drawn here, as PNG, comes in like one from the clipboard.
    pub fn add_picture(&mut self, place: FilePlace, png: Arc<Vec<u8>>) {
        let arrived = Arrived {
            picture: Some(png),
            ..Arrived::default()
        };
        self.coming.push((place, Coming::Ready(Box::new(arrived))));
    }

    /// What came in for `place`.
    pub fn take(&mut self, place: FilePlace) -> Option<Arrived> {
        let at = self
            .coming
            .iter()
            .position(|(of, coming)| *of == place && matches!(coming, Coming::Ready(_)))?;
        match self.coming.remove(at) {
            (_, Coming::Ready(arrived)) => Some(*arrived),
            _ => None,
        }
    }

    /// Takes the dialog and the first look at the files further.
    fn go_on(&mut self, ctx: &egui::Context, is_premium: bool) {
        self.coming.retain_mut(|(_, coming)| {
            if let Coming::Dialog(wish, call) = coming {
                match call.poll() {
                    PlatformCallState::Pending => return true,
                    PlatformCallState::Done(paths) if !paths.is_empty() => {
                        *coming = Coming::Files(wish.clone(), look_at(paths, is_premium, ctx));
                    }
                    PlatformCallState::Done(_) | PlatformCallState::Lost => return false,
                }
            }
            if let Coming::Clipboard(call) = coming {
                match call.poll() {
                    PlatformCallState::Pending => return true,
                    PlatformCallState::Done(content) if !content.paths.is_empty() => {
                        *coming =
                            Coming::Files(Wish::default(), look_at(content.paths, is_premium, ctx));
                    }
                    PlatformCallState::Done(ClipboardFiles {
                        picture: picture @ Some(_),
                        ..
                    }) => {
                        *coming = Coming::Ready(Box::new(Arrived {
                            picture,
                            ..Arrived::default()
                        }));
                    }
                    PlatformCallState::Done(_) | PlatformCallState::Lost => return false,
                }
            }
            if let Coming::Files(wish, call) = coming {
                match call.poll() {
                    PlatformCallState::Pending => return true,
                    PlatformCallState::Done(files) => {
                        *coming = Coming::Ready(Box::new(Arrived {
                            files,
                            as_photos: wish.as_photos,
                            replaces: wish.replaces.take(),
                            ..Arrived::default()
                        }));
                    }
                    PlatformCallState::Lost => return false,
                }
            }
            true
        });
    }

    fn track_drag(&mut self, ctx: &egui::Context, frame: EntryFrame) {
        let (hovered, dropped) = ctx.input(|i| {
            let hovered: Vec<PathBuf> = i
                .raw
                .hovered_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect();
            let dropped: Vec<PathBuf> = i
                .raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect();
            (hovered, dropped)
        });
        if !dropped.is_empty() {
            let area = self.area_under_pointer(ctx, frame);
            let state = self.drag.state.take();
            self.drag = Drag::default();
            let Some(place) = frame.place.filter(|_| area != Under::Outside) else {
                return;
            };
            ctx.input_mut(|i| i.raw.dropped_files.clear());
            let as_photos = match area {
                Under::Photos => Some(true),
                Under::Files
                    if matches!(
                        state,
                        Some(MimeDataState::PhotoFiles | MimeDataState::MediaFiles)
                    ) =>
                {
                    Some(false)
                }
                _ => None,
            };
            let as_photos = as_photos.filter(|_| !frame.box_open);
            let call = look_at(dropped, frame.is_premium, ctx);
            self.coming
                .push((place, Coming::Files(Wish::way(as_photos), call)));
            return;
        }
        if hovered != self.drag.paths {
            self.drag = Drag {
                kind: (!hovered.is_empty()).then(|| {
                    let paths = hovered.clone();
                    PlatformCall::spawn("drag-files", Some(ctx.clone()), move || kind_of(&paths))
                }),
                paths: hovered,
                state: None,
            };
        }
        if let Some(call) = &self.drag.kind {
            match call.poll() {
                PlatformCallState::Pending => {}
                PlatformCallState::Done(state) => {
                    self.drag.state = Some(state);
                    self.drag.kind = None;
                }
                PlatformCallState::Lost => self.drag.kind = None,
            }
        }
        if !self.drag.paths.is_empty() {
            ctx.request_repaint_after(DRAG_FRAME);
        }
    }

    /// Whether files are dragged over the window and what they are is known.
    #[must_use]
    pub const fn drag_known(&self) -> bool {
        self.drag.state.is_some()
    }

    fn track_paste(&mut self, ctx: &egui::Context, frame: EntryFrame) {
        let now = ctx.input(|i| i.time);
        let place = frame.place.filter(|_| frame.field_active);
        // Files go where they were pasted. The keys were for the field that is gone: here they would write,
        // or send, into another chat.
        if let Some((call, _, asked_for)) = self
            .paste
            .asked
            .take_if(|(_, _, asked_for)| frame.place != Some(*asked_for))
        {
            self.coming.push((asked_for, Coming::Clipboard(call)));
            self.paste.held.clear();
        }
        if let Some((place, since)) = self.paste.opening {
            self.hold_keys(ctx);
            let coming = self
                .coming
                .iter()
                .any(|(of, coming)| *of == place && !matches!(coming, Coming::Dialog(..)));
            let here = frame.place == Some(place);
            let waits = here && (coming || (frame.box_open && !frame.box_ready));
            if waits && now - since < CLIPBOARD_LIMIT {
                ctx.request_repaint_after(DRAG_FRAME);
                return;
            }
            self.paste.opening = None;
            let mut held = std::mem::take(&mut self.paste.held);
            if !here {
                return;
            }
            if !frame.box_ready {
                // Without the box Enter would send the text alone.
                held.retain(|event| !is_enter(event));
            }
            ctx.input_mut(|i| i.events.splice(0..0, held).for_each(drop));
            return;
        }
        if self.paste.asked.is_none() {
            let paste = &mut self.paste;
            let found = ctx.input_mut(|i| {
                paste.command_seen |= i.modifiers.command;
                let mut found = None;
                for (at, event) in i.events.iter().enumerate() {
                    match event {
                        Event::Paste(_) | Event::PasteImage(_) => {
                            // The key comes up later: that is no second paste.
                            paste.v_down = true;
                            found = found.or(Some(at));
                        }
                        Event::Key {
                            key: Key::V,
                            pressed: true,
                            ..
                        } => paste.v_down = true,
                        Event::Key {
                            key: Key::V,
                            pressed: false,
                            ..
                        } => {
                            if !paste.v_down && paste.command_seen {
                                found = found.or(Some(at));
                            }
                            paste.v_down = false;
                            paste.command_seen = i.modifiers.command;
                        }
                        Event::WindowFocused(_) => {
                            paste.v_down = false;
                            paste.command_seen = false;
                        }
                        _ => {}
                    }
                }
                let at = found.filter(|_| place.is_some())?;
                let mut later = i.events.split_off(at);
                let (keys, others) = later.drain(..).partition(is_typed);
                i.events.extend::<Vec<Event>>(others);
                Some::<Vec<Event>>(keys)
            });
            let Some(held) = found else {
                return;
            };
            let Some((sources, place)) = self.sources.clone().zip(place) else {
                return;
            };
            self.paste.held = held;
            let call =
                PlatformCall::spawn("clipboard", Some(ctx.clone()), move || sources.clipboard());
            self.paste.asked = Some((call, now, place));
        } else {
            self.hold_keys(ctx);
        }
        let Some((call, since, _)) = &self.paste.asked else {
            return;
        };
        let content = match call.poll() {
            PlatformCallState::Pending if now - since < CLIPBOARD_LIMIT => {
                ctx.request_repaint_after(DRAG_FRAME);
                return;
            }
            PlatformCallState::Pending | PlatformCallState::Lost => ClipboardFiles::default(),
            PlatformCallState::Done(content) => content,
        };
        self.paste.asked = None;
        let mut held = std::mem::take(&mut self.paste.held);
        let pasted = match held.first() {
            Some(Event::Paste(_) | Event::PasteImage(_)) => Some(held.remove(0)),
            _ => None,
        };
        let picture = content.picture.or_else(|| match &pasted {
            Some(Event::PasteImage(image)) => png_of(image).map(Arc::new),
            _ => None,
        });
        if let Some(place) = frame.place
            && (picture.is_some() || !content.paths.is_empty())
        {
            // What was typed after the paste is for the box, Enter too.
            self.paste.opening = Some((place, now));
            self.paste.held = std::mem::take(&mut held);
        }
        match frame.place {
            Some(place) if !content.paths.is_empty() => {
                let call = look_at(content.paths, frame.is_premium, ctx);
                self.coming
                    .push((place, Coming::Files(Wish::default(), call)));
            }
            Some(place) if picture.is_some() => {
                let arrived = Arrived {
                    picture,
                    text_on_cancel: match pasted {
                        Some(Event::Paste(text)) => text,
                        _ => String::new(),
                    },
                    ..Arrived::default()
                };
                self.coming.push((place, Coming::Ready(Box::new(arrived))));
            }
            _ => held.splice(0..0, pasted).for_each(drop),
        }
        ctx.input_mut(|i| {
            held.append(&mut i.events);
            i.events = held;
        });
        ctx.request_repaint();
    }

    /// Keeps what is typed for later.
    fn hold_keys(&mut self, ctx: &egui::Context) {
        let Paste {
            held,
            v_down,
            command_seen,
            ..
        } = &mut self.paste;
        ctx.input_mut(|i| {
            if i.key_released(Key::V) {
                // The end of this paste: the next one may tell of nothing but its release.
                *v_down = false;
                *command_seen = i.modifiers.command;
            }
            let (keys, others) = i.events.drain(..).partition::<Vec<_>, _>(is_typed);
            held.extend(keys);
            i.events = others;
        });
    }

    /// Paints the drop areas over `frame.rect` while files are dragged over it.
    pub fn paint_drag(&self, ui: &Ui, frame: EntryFrame, colors: &HistoryColors) {
        let Some(state) = self.drag.state.filter(|_| frame.place.is_some()) else {
            return;
        };
        let under = self.area_under_pointer(ui.ctx(), frame);
        if under == Under::Outside {
            return;
        }
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("tg_drag_areas"));
        let painter = ui.ctx().layer_painter(layer).with_clip_rect(frame.rect);
        let areas = Areas::of(state, frame);
        for (rect, icon, title, subtitle, own) in areas.shown() {
            let color = if under == own {
                colors.active_text_fg
            } else {
                colors.sub_text_fg
            };
            paint_area(&painter, rect, icon, &title, &subtitle, color, colors);
        }
    }

    fn area_under_pointer(&self, ctx: &egui::Context, frame: EntryFrame) -> Under {
        let Some(pos) = self.pointer(ctx) else {
            return Under::Unknown;
        };
        if !frame.rect.contains(pos) {
            return Under::Outside;
        }
        let state = self.drag.state.unwrap_or(MimeDataState::Files);
        let areas = Areas::of(state, frame);
        match (areas.files, areas.photos) {
            (_, Some(photos)) if photos.contains(pos) => Under::Photos,
            (Some(files), _) if files.contains(pos) => Under::Files,
            _ => Under::Unknown,
        }
    }

    /// The pointer in points of this window.
    fn pointer(&self, ctx: &egui::Context) -> Option<Pos2> {
        let (x, y) = self.sources.as_ref()?.pointer()?;
        let scale = f64::from(ctx.pixels_per_point());
        let window = ctx.input(|i| i.viewport().inner_rect)?;
        let on_screen = Pos2::new((x / scale) as f32, (y / scale) as f32);
        Some(on_screen - window.min.to_vec2())
    }
}

fn is_enter(event: &Event) -> bool {
    matches!(
        event,
        Event::Key {
            key: Key::Enter,
            ..
        }
    )
}

/// Typed text and keys, which must not overtake a paste.
fn is_typed(event: &Event) -> bool {
    matches!(
        event,
        Event::Text(_)
            | Event::Key { .. }
            | Event::Paste(_)
            | Event::PasteImage(_)
            | Event::Cut
            | Event::Copy
            | Event::Ime(_)
    )
}

fn png_of(image: &egui::ColorImage) -> Option<Vec<u8>> {
    let pixels = image
        .pixels
        .iter()
        .flat_map(|c| c.to_srgba_unmultiplied())
        .collect();
    let image = image::RgbaImage::from_raw(image.size[0] as u32, image.size[1] as u32, pixels)?;
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()?;
    Some(out.into_inner())
}

fn look_at(
    paths: Vec<PathBuf>,
    is_premium: bool,
    ctx: &egui::Context,
) -> PlatformCall<ListedFiles> {
    PlatformCall::spawn("list-files", Some(ctx.clone()), move || {
        list_files(paths, is_premium)
    })
}

/// `ComputeMimeDataState`. Asks the disk.
fn kind_of(paths: &[PathBuf]) -> MimeDataState {
    let entries: Vec<DraggedFileEntry> = paths
        .iter()
        .map(|path| {
            let shown = path.to_string_lossy().into_owned();
            let found = std::fs::metadata(path).ok();
            let mime = tg_media::document::mime_type_for_filename(&shown)
                .map_or("application/octet-stream", |known| known.name);
            DraggedFileEntry {
                is_local: true,
                is_dir: found.as_ref().is_some_and(std::fs::Metadata::is_dir),
                size: found.map_or(0, |m| i64::try_from(m.len()).unwrap_or(i64::MAX)),
                mime: mime.to_owned(),
                image_readable: mime.starts_with("image/"),
                path: shown,
            }
        })
        .collect();
    compute_mime_data_state(false, false, &entries)
}

/// What is under the dragged files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Under {
    /// The system does not tell, or it is between the areas.
    Unknown,
    /// Another part of the window.
    Outside,
    Files,
    Photos,
}

/// The two areas (`DragArea::SetupDragAreaToContainer`).
struct Areas {
    state: MimeDataState,
    box_open: bool,
    files: Option<Rect>,
    photos: Option<Rect>,
}

type Area = (Rect, tg_ui::tg_style::Icon, String, String, Under);

impl Areas {
    fn of(state: MimeDataState, frame: EntryFrame) -> Self {
        let full = Rect::from_min_max(
            frame.rect.min + Vec2::new(0.0, 10.0),
            frame.rect.max - Vec2::new(0.0, 10.0),
        );
        let (files, photos) = match state {
            MimeDataState::None | MimeDataState::Folder => (None, None),
            _ if frame.box_open => (Some(full), None),
            MimeDataState::Files | MimeDataState::FilesArchive => (Some(full), None),
            MimeDataState::Image => (None, Some(full)),
            MimeDataState::PhotoFiles | MimeDataState::MediaFiles => {
                // The area for files is the smaller one while photos go as photos.
                let share = if full.height() / 3.0 < 160.0 {
                    0.5
                } else {
                    1.0 / 3.0
                };
                let split = full.top() + full.height() * share;
                (
                    Some(Rect::from_min_max(full.min, Pos2::new(full.right(), split))),
                    Some(Rect::from_min_max(Pos2::new(full.left(), split), full.max)),
                )
            }
        };
        Self {
            state,
            box_open: frame.box_open,
            files,
            photos,
        }
    }

    fn shown(&self) -> Vec<Area> {
        use tg_lang::tr;
        let mut out: Vec<Area> = Vec::new();
        if let Some(rect) = self.files {
            let (title, subtitle) = match self.state {
                _ if self.box_open => (tr::lng_drag_files_here(), String::new()),
                MimeDataState::PhotoFiles => (
                    tr::lng_drag_images_here(),
                    tr::lng_drag_to_send_no_compression(),
                ),
                _ => (tr::lng_drag_files_here(), tr::lng_drag_to_send_files()),
            };
            out.push((rect, st::drag_icon_files, title, subtitle, Under::Files));
        }
        if let Some(rect) = self.photos {
            let (title, subtitle) = match self.state {
                MimeDataState::MediaFiles => {
                    (tr::lng_drag_media_here(), tr::lng_drag_to_send_media())
                }
                _ => (tr::lng_drag_photos_here(), tr::lng_drag_to_send_quick()),
            };
            out.push((rect, st::drag_icon_media, title, subtitle, Under::Photos));
        }
        out
    }
}

/// `DragArea::paintEvent`.
fn paint_area(
    painter: &egui::Painter,
    rect: Rect,
    icon: tg_ui::tg_style::Icon,
    title: &str,
    subtitle: &str,
    color: Color32,
    colors: &HistoryColors,
) {
    let inner = rect.shrink2(Vec2::new(20.0, 10.0));
    painter.rect_filled(
        inner.translate(Vec2::new(0.0, 1.0)).expand(1.0),
        CornerRadius::same(10),
        Color32::from_black_alpha(40),
    );
    painter.rect_filled(inner, CornerRadius::same(9), colors.bar_bg);
    painter.rect_stroke(
        inner,
        CornerRadius::same(9),
        Stroke::new(1.0, colors.divider),
        egui::StrokeKind::Inside,
    );
    // A narrow window gets smaller text instead of a cut one.
    let scale = ((inner.width() - 24.0) / 400.0).clamp(0.5, 1.0);
    let with_icon = inner.height() >= 170.0;
    let mut top = inner.center().y - 36.0;
    if with_icon {
        top += 34.0;
        tg_app_core::ui_icons::paint_style_tinted(
            painter,
            Rect::from_center_size(Pos2::new(inner.center().x, top - 36.0), Vec2::splat(64.0)),
            icon,
            color,
        );
    }
    let font = |size: f32| egui::FontId::new(size * scale, tg_ui::fonts::family_semibold());
    let x = inner.center().x;
    painter.text(
        Pos2::new(x, top),
        Align2::CENTER_TOP,
        title,
        font(27.0),
        color,
    );
    painter.text(
        Pos2::new(x, top + 46.0),
        Align2::CENTER_TOP,
        subtitle,
        font(19.0),
        color,
    );
}

/// The note for files that were chosen but cannot be sent (`ShowSendError`, `FileSizeLimitBox`).
#[must_use]
pub fn refused_note(refused: &[RefusedFile], is_premium: bool) -> Option<String> {
    use tg_chat::media_prepare::PreparedListError as Error;
    use tg_lang::tr;
    let first = refused.first()?;
    let mut note = match first.error {
        Error::Directory => format!(
            "\u{201c}{}\u{201d} is a folder. Folders can't be sent, choose the files in it.",
            first.name
        ),
        Error::TooLargeFile => {
            let text = |gigabytes: i64| tr::lng_file_size_limit(gigabytes);
            let about = tr::lng_file_size_limit1(&if is_premium { text(4) } else { text(2) });
            let more = if is_premium {
                String::new()
            } else {
                format!(" {}", tr::lng_file_size_limit2(&text(4)).replace("**", ""))
            };
            format!("{}: {about}{more}", first.name)
        }
        Error::NonLocalUrl => format!("{} can't be sent: its name can't be read.", first.name),
        Error::Unreadable => format!(
            "{} can't be read. Another program may be using it, or you have no rights to open it.",
            first.name
        ),
        Error::EmptyFile | Error::None => tr::lng_send_image_empty(&first.name),
    };
    if refused.len() > 1 {
        note.push_str(&format!(" {} more files were left out.", refused.len() - 1));
    }
    Some(note)
}
