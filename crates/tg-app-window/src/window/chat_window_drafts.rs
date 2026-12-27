//! The field of a separate chat window is the draft of its chat, as in the main window: the view of
//! the window ([`tg_app_history::history::HistoryWidget::show_place`]) opens with the draft, saves
//! what is typed a moment later, and takes over a draft changed elsewhere while nothing was typed.
//! This is what is left to do for all windows at once.

use tg_app_core::history::backend::HistoryBackend;

use super::chat_preview::SavedWindowsManager;

impl SavedWindowsManager {
    /// Saves every field now: the windows are about to go.
    pub fn save_drafts(&mut self, backend: &mut dyn HistoryBackend) {
        self.lists.keep_only(&self.open, backend);
        self.lists.save_drafts(backend);
    }
}

#[cfg(test)]
mod tests {
    use super::super::chat_preview::SavedChatWindow;
    use super::*;
    use tg_app_core::core_types::dto::rich_compose::RichThreadDraft;
    use tg_app_core::history::sections_model::ThreadKey;
    use tg_app_core::stand_in::theme::Palette;
    use tg_app_core::stand_in::types::{MsgId, PeerId};
    use tg_app_history::history::compose::ComposeShortcut;
    use tg_app_history::history::mock::MockHistoryStore;
    use tg_text::TextWithEntities;

    fn peer() -> PeerId {
        PeerId::from_user(1001)
    }

    fn other() -> PeerId {
        PeerId::from_user(1002)
    }

    fn windows(peers: &[PeerId]) -> SavedWindowsManager {
        let mut windows = SavedWindowsManager::new();
        for &peer in peers {
            windows.open_window(SavedChatWindow::new(peer, "Chat"));
        }
        windows
    }

    fn draft(text: &str) -> Option<RichThreadDraft> {
        Some(RichThreadDraft {
            text: TextWithEntities::simple(text),
            ..RichThreadDraft::default()
        })
    }

    fn stored(backend: &MockHistoryStore, peer: PeerId) -> Option<String> {
        backend
            .load_rich_draft(ThreadKey::Main(peer))
            .map(|d| d.text.text)
    }

    fn newest(backend: &MockHistoryStore, peer: PeerId) -> String {
        let slice = backend.load_slice_around(peer, MsgId::SHOW_AT_END, 1, 0);
        slice.messages.last().expect("a message").text.text.clone()
    }

    /// A frame of all windows `at` seconds.
    fn frame(
        windows: &mut SavedWindowsManager,
        backend: &mut dyn HistoryBackend,
        ctx: &egui::Context,
        at: f64,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 800.0),
            )),
            time: Some(at),
            ..egui::RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let _ = windows.show_viewports(ui.ctx(), &Palette::day(), false, backend);
        });
        out.textures_delta.clear();
    }

    fn field(windows: &mut SavedWindowsManager, peer: PeerId) -> &mut String {
        let view = windows.lists.get(peer.0).expect("the view of the window");
        &mut view.compose_mut().text
    }

    fn press_send(windows: &mut SavedWindowsManager, peer: PeerId) {
        let view = windows.lists.get(peer.0).expect("the view of the window");
        view.compose_mut().pending_shortcut = Some(ComposeShortcut::Send);
    }

    #[test]
    fn a_window_opens_with_the_draft_and_does_not_overwrite_it() {
        let mut backend = MockHistoryStore::new();
        backend.save_rich_draft(ThreadKey::Main(peer()), draft("half a thought"));
        let mut windows = windows(&[peer()]);
        let ctx = egui::Context::default();
        frame(&mut windows, &mut backend, &ctx, 0.1);
        assert_eq!(field(&mut windows, peer()), "half a thought");
        frame(&mut windows, &mut backend, &ctx, 60.0);
        windows.save_drafts(&mut backend);
        assert_eq!(stored(&backend, peer()).as_deref(), Some("half a thought"));

        // Changed in the main window: the untouched field follows.
        backend.save_rich_draft(ThreadKey::Main(peer()), draft("the whole thought"));
        frame(&mut windows, &mut backend, &ctx, 120.0);
        assert_eq!(field(&mut windows, peer()), "the whole thought");
    }

    #[test]
    fn typed_text_is_saved_after_a_moment_on_close_and_at_exit() {
        let mut backend = MockHistoryStore::new();
        let mut windows = windows(&[peer(), other()]);
        let ctx = egui::Context::default();
        frame(&mut windows, &mut backend, &ctx, 0.1);
        *field(&mut windows, peer()) = "typed".to_owned();
        frame(&mut windows, &mut backend, &ctx, 1.0);
        assert_eq!(stored(&backend, peer()), None, "still typing");
        frame(&mut windows, &mut backend, &ctx, 5.0);
        assert_eq!(stored(&backend, peer()).as_deref(), Some("typed"));

        *field(&mut windows, peer()) = "typed, then closed".to_owned();
        assert!(windows.close_window(peer()));
        frame(&mut windows, &mut backend, &ctx, 5.1);
        assert_eq!(
            stored(&backend, peer()).as_deref(),
            Some("typed, then closed")
        );
        assert_eq!(windows.reopen_last_closed(), Some(peer()));
        frame(&mut windows, &mut backend, &ctx, 5.2);
        assert_eq!(field(&mut windows, peer()), "typed, then closed");

        *field(&mut windows, other()) = "typed at exit".to_owned();
        windows.save_drafts(&mut backend);
        assert_eq!(stored(&backend, other()).as_deref(), Some("typed at exit"));
    }

    #[test]
    fn sending_from_a_window_sends_and_drops_the_draft() {
        let mut backend = MockHistoryStore::new();
        backend.save_rich_draft(ThreadKey::Main(peer()), draft("see you at six"));
        let mut windows = windows(&[peer()]);
        let ctx = egui::Context::default();
        frame(&mut windows, &mut backend, &ctx, 0.1);
        press_send(&mut windows, peer());
        frame(&mut windows, &mut backend, &ctx, 0.2);
        assert_eq!(newest(&backend, peer()), "see you at six");
        assert_eq!(stored(&backend, peer()), None);
        frame(&mut windows, &mut backend, &ctx, 60.0);
        assert_eq!(field(&mut windows, peer()), "");
    }

    #[test]
    fn a_refused_text_returns_to_the_window() {
        let mut backend = MockHistoryStore::new();
        let mut windows = windows(&[peer()]);
        let ctx = egui::Context::default();
        frame(&mut windows, &mut backend, &ctx, 0.1);
        *field(&mut windows, peer()) = "for you".to_owned();
        press_send(&mut windows, peer());
        backend.refuse_sends("CHAT_WRITE_FORBIDDEN");
        frame(&mut windows, &mut backend, &ctx, 0.2);
        assert_eq!(field(&mut windows, peer()), "for you");
        assert_ne!(newest(&backend, peer()), "for you");
    }
}
