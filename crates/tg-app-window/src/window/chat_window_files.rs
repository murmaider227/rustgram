//! Files in a separate chat window: the attach button, drag and drop, paste and the send files box
//! are those of its view, as in the main window (`SeparateType::Chat` shows a whole
//! `HistoryWidget`).

use std::sync::Arc;

use tg_app_history::history::file_entry::FileSources;

use super::chat_preview::SavedWindowsManager;

impl SavedWindowsManager {
    /// Connects the windows to the file dialog, drag and drop and the clipboard.
    pub fn set_file_sources(&mut self, sources: Option<Arc<dyn FileSources>>) {
        self.lists.set_file_sources(sources);
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use super::super::chat_preview::SavedChatWindow;
    use super::*;
    use tg_app_core::history::backend::HistoryBackend;
    use tg_app_core::history::backend::HistoryMedia;
    use tg_app_core::stand_in::theme::Palette;
    use tg_app_core::stand_in::types::{MsgId, PeerId};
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
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let _ = windows.show_viewports(ui.ctx(), &Palette::day(), false, &mut backend);
        });
        out.textures_delta.clear();
        let view = windows.lists.get(peer.0).expect("the view");
        view.compose_mut().text = "The plan".to_owned();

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
                let _ = windows.show_viewports(ui.ctx(), &Palette::day(), false, &mut backend);
            });
            out.textures_delta.clear();
            let view = windows.lists.get(peer.0).expect("the view");
            if view.is_attach_box_open() {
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
        let view = windows.lists.get(peer.0).expect("the view");
        assert_eq!(view.compose_mut().text, "");
    }
}
