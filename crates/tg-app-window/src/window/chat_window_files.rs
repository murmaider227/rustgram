//! Files in a separate chat window: the attach button, drag and drop, paste and the send files box,
//! as in the main window (`SeparateType::Chat` shows a whole `HistoryWidget`).

use std::collections::HashMap;
use std::sync::Arc;

use egui::Ui;
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::history::sections_model::{ThreadKey, format_schedule_badge};
use tg_app_core::stand_in::types::{MsgId, PeerId, PeerKind};
use tg_app_core::user_error::{self, UserFacingError};
use tg_app_history::history::attach_desk::{
    AttachButton, DeskAction, DeskView, FileDesk, SendTerms,
};
use tg_app_history::history::compose_boxes::AttachFilesBoxState;
use tg_app_history::history::file_entry::{EntryFrame, FilePlace, FileSources};
use tg_app_history::history::theme::HistoryColors;
use tg_app_history::history::user_errors::send_target;

use super::chat_preview::{SavedChatWindow, SavedWindowsManager};

/// What to tell after files were handled.
#[derive(Debug)]
pub enum WindowNote {
    /// A plain note.
    Text(String),
    /// The server or the queue refused.
    Error(UserFacingError),
}

/// The files of one window.
#[derive(Debug, Default)]
pub(super) struct WindowDesk {
    desk: FileDesk,
    sendbox: Option<AttachFilesBoxState>,
    frame: EntryFrame,
    pub(super) button: AttachButton,
    action: Option<DeskAction>,
    now_unix: i64,
    is_saved: bool,
    can_when_online: bool,
    was_open: bool,
}

/// The files of the separate windows, by chat.
#[derive(Debug, Default)]
pub(super) struct WindowFiles {
    sources: Option<Arc<dyn FileSources>>,
    is_premium: bool,
    desks: HashMap<i64, WindowDesk>,
}

impl WindowFiles {
    pub(super) fn of(&mut self, window: &SavedChatWindow) -> &mut WindowDesk {
        let desk = self.desks.entry(window.peer_id).or_default();
        desk.frame.is_premium = self.is_premium;
        if desk.button.shown != self.sources.is_some() {
            desk.button.shown = self.sources.is_some();
            desk.desk.entry.set_sources(self.sources.clone());
        }
        desk
    }
}

fn place(window: &SavedChatWindow) -> FilePlace {
    let peer_id = PeerId(window.peer_id);
    FilePlace {
        thread: (window.topic_root_id != 0).then_some(ThreadKey::Topic {
            peer_id,
            topic_root_id: MsgId(window.topic_root_id),
        }),
        ..FilePlace::chat(peer_id)
    }
}

/// The field of a window.
pub(super) fn field_id(window: &SavedChatWindow) -> egui::Id {
    egui::Id::unique(("sep_chat_field", window.peer_id))
}

impl WindowDesk {
    /// Takes drops and pastes before the field of the window sees them.
    pub(super) fn begin(&mut self, ui: &Ui, window: &SavedChatWindow) {
        let focused = ui.memory(|m| m.focused());
        let in_caption = self.sendbox.as_ref().is_some_and(|b| b.caption_focused);
        self.frame = EntryFrame {
            place: Some(place(window)),
            rect: ui.ctx().content_rect(),
            field_active: focused.is_none_or(|id| id == field_id(window)) || in_caption,
            is_premium: self.frame.is_premium,
            box_open: self.sendbox.is_some(),
            box_ready: self.sendbox.as_ref().is_some_and(|b| b.shown),
        };
        self.desk.entry.begin_frame(ui.ctx(), self.frame);
        if let Some(sendbox) = &mut self.sendbox
            && !self.desk.asks_time()
        {
            sendbox.take_enter(ui.ctx());
        }
    }

    /// Shows the box and the drop areas over the window.
    pub(super) fn end(&mut self, ui: &mut Ui, window: &SavedChatWindow, colors: &HistoryColors) {
        let view = DeskView {
            place: place(window),
            now_unix: self.now_unix,
            title: &window.title,
            is_saved: self.is_saved,
            can_when_online: self.can_when_online,
        };
        if self.action.is_none() {
            self.action = self.desk.show_box(ui, &view, &mut self.sendbox, colors);
        }
        if self.sendbox.is_some() {
            self.was_open = true;
        } else if std::mem::take(&mut self.was_open) {
            ui.memory_mut(|m| m.request_focus(field_id(window)));
        }
        self.desk.entry.paint_drag(ui, self.frame, colors);
    }

    /// Opens what came in and sends what was confirmed.
    fn go_on(
        &mut self,
        window: &mut SavedChatWindow,
        backend: &mut dyn HistoryBackend,
        now_unix: i64,
        ctx: &egui::Context,
        notes: &mut Vec<WindowNote>,
    ) -> Option<bool> {
        let place = place(window);
        let summary = backend.peer_info(place.peer_id).map(|info| info.summary);
        let kind = summary.as_ref().map_or(PeerKind::User, |s| s.kind);
        self.now_unix = now_unix;
        self.is_saved = summary.is_some_and(|s| s.is_saved_messages);
        self.can_when_online = kind == PeerKind::User && !self.is_saved;
        if let Some(as_photos) = self.button.pressed.take() {
            let note = self.desk.choose(place, as_photos, backend, now_unix, ctx);
            notes.extend(note.map(WindowNote::Text));
        }
        while let Some(arrived) = self.desk.entry.take(place) {
            let note = self.desk.open(
                place,
                arrived,
                &window.draft_text,
                &mut self.sendbox,
                self.frame.is_premium,
                backend,
                now_unix,
                ctx,
            );
            notes.extend(note.map(WindowNote::Text));
        }
        let mut sent = None;
        match self.action.take() {
            Some(DeskAction::Submit(files, at)) => {
                let draft = backend.load_rich_draft(ThreadKey::Main(place.peer_id));
                let draft = draft.filter(|_| place.thread.is_none()).unwrap_or_default();
                let terms = SendTerms {
                    reply_to: draft.reply_to,
                    reply_quote: draft.reply_quote,
                    ..SendTerms::default()
                };
                let sendbox = &mut self.sendbox;
                let done = self
                    .desk
                    .send(&files, at, place, &terms, sendbox, backend, now_unix);
                sent = (!done.messages.is_empty()).then_some(done.took_text);
                notes.extend(done.note.map(WindowNote::Text));
                match (done.refused, at) {
                    (Some(error), _) => notes.push(WindowNote::Error(user_error::send_message(
                        &error,
                        send_target(kind),
                    ))),
                    (None, Some(at)) if sent.is_some() => {
                        notes.push(WindowNote::Text(format_schedule_badge(at)));
                    }
                    _ => {}
                }
            }
            Some(DeskAction::Stash) => notes.push(WindowNote::Text(
                "Files can only be stashed in the main window.".to_owned(),
            )),
            Some(DeskAction::CaptionLimit) => {
                let limit = self.sendbox.as_ref().map_or(0, |b| b.caption_limit());
                notes.push(WindowNote::Text(format!(
                    "The caption can have {limit} characters at most."
                )));
            }
            Some(DeskAction::Note(note)) => notes.push(WindowNote::Text(note)),
            None => {}
        }
        if let Some(text) = self.desk.text_back(&self.sendbox) {
            window.draft_text.push_str(&text);
        }
        sent
    }
}

impl SavedWindowsManager {
    /// Connects the windows to the file dialog, drag and drop and the clipboard.
    pub fn set_file_sources(&mut self, sources: Option<Arc<dyn FileSources>>) {
        self.files.sources = sources;
        self.files.desks.clear();
    }

    /// Opens files that came into the windows, and sends from their boxes. Call every frame.
    pub fn sync_files(
        &mut self,
        backend: &mut dyn HistoryBackend,
        is_premium: bool,
        now_unix: i64,
        ctx: &egui::Context,
    ) -> Vec<WindowNote> {
        let mut notes = Vec::new();
        self.files.is_premium = is_premium;
        let open = &self.open;
        self.files
            .desks
            .retain(|peer_id, _| open.iter().any(|w| w.peer_id == *peer_id));
        let mut sent = Vec::new();
        for window in &mut self.open {
            if let Some(desk) = self.files.desks.get_mut(&window.peer_id)
                && let Some(with_text) = desk.go_on(window, backend, now_unix, ctx, &mut notes)
            {
                sent.push((window.peer_id, with_text));
            }
        }
        for (peer_id, with_text) in sent {
            self.files_sent(peer_id, with_text, backend);
        }
        notes
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use super::*;
    use tg_app_core::history::backend::HistoryMedia;
    use tg_app_core::stand_in::theme::Palette;
    use tg_app_history::history::file_entry::ClipboardFiles;
    use tg_app_history::history::mock::MockHistoryStore;

    #[derive(Debug)]
    struct NoDesktop;

    impl FileSources for NoDesktop {
        fn pick(&self, _media_only: bool) -> Vec<PathBuf> {
            Vec::new()
        }
        fn clipboard(&self) -> ClipboardFiles {
            ClipboardFiles::default()
        }
        fn pointer(&self) -> Option<(f64, f64)> {
            None
        }
    }

    #[derive(Debug)]
    struct Dropped(PathBuf);

    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            Err("not asked".to_owned())
        }
    }

    #[test]
    fn a_file_dropped_on_a_separate_window_goes_to_its_chat_with_the_text() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("plan.txt");
        std::fs::write(&path, b"plan").expect("file");
        let peer = PeerId::from_user(1001);
        let mut backend = MockHistoryStore::new();
        let mut windows = SavedWindowsManager::new();
        windows.open_window(SavedChatWindow::new(peer, "Sam"));
        windows.set_file_sources(Some(Arc::new(NoDesktop)));
        windows.sync_drafts(&mut backend, 0);
        windows.open[0].draft_text = "The plan".to_owned();

        let ctx = egui::Context::default();
        let last = |backend: &MockHistoryStore| {
            let slice = backend.load_slice_around(peer, MsgId::SHOW_AT_END, 5, 0);
            slice.messages.last().cloned().expect("a message")
        };
        let before = last(&backend).id;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 800.0),
            )),
            dropped_files: vec![Arc::new(Dropped(path))],
            ..egui::RawInput::default()
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        while last(&backend).id == before {
            assert!(Instant::now() < deadline, "the file was not sent");
            let mut out = ctx.run_ui(input.take(), |ui| {
                let _ = windows.show_viewports(ui.ctx(), &Palette::day(), |_| Vec::new());
            });
            out.textures_delta.clear();
            let notes = windows.sync_files(&mut backend, false, 0, &ctx);
            assert!(notes.is_empty(), "{notes:?}");
            if windows.files.desks[&peer.0].sendbox.is_some() {
                input.events.push(egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        let sent = last(&backend);
        assert!(
            matches!(&sent.media, Some(HistoryMedia::Document(d)) if d.file_name.ends_with("plan.txt")),
            "{:?}",
            sent.media
        );
        assert_eq!(sent.text.text, "The plan");
        assert_eq!(windows.open[0].draft_text, "");
    }
}
