//! One player for all chats, windows and accounts (`Media::Player::Instance`). It is with the
//! window the person looks at: its bar is there, and the messages there show what plays.

use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_history::history::HistoryWidget;
use tg_app_media::media::player_bar::AudioPlayerBar;
use tg_audio::AudioType;

use super::chat_preview::SavedWindowsManager;
use super::controller::WindowController;

impl SavedWindowsManager {
    /// Brings the player to the view in front: `main` when `is_main_in_front`, or that of the
    /// separate window that has the focus. Without a window in front it stays where it is, and that
    /// of a closed window goes to `main`.
    pub(super) fn let_player_follow(&mut self, main: &mut HistoryWidget, is_main_in_front: bool) {
        main.settle_player();
        for view in self.lists.views.values_mut() {
            view.settle_player();
        }
        let open: Vec<i64> = self.open.iter().map(|window| window.peer_id).collect();
        let closed = self.lists.views.iter_mut();
        for (_, view) in closed.filter(|(peer_id, _)| !open.contains(peer_id)) {
            if !view.has_track() {
                continue;
            }
            if main.has_track() {
                // A song waits there for the voice message of the window that goes.
                view.stop_player();
            } else {
                view.hand_player_to(main);
            }
        }
        let front = self
            .lists
            .front
            .filter(|peer_id| !is_main_in_front && open.contains(peer_id));
        let Some(front) = front.and_then(|peer_id| self.lists.views.remove_entry(&peer_id)) else {
            if is_main_in_front && !main.has_track() {
                let mut views = self.lists.views.values_mut();
                if let Some(view) = views.find(|view| view.has_track()) {
                    view.hand_player_to(main);
                }
            }
            return;
        };
        let (peer_id, mut view) = front;
        if !view.has_track() {
            if main.has_track() {
                main.hand_player_to(&mut view);
            } else if let Some(other) = self.lists.views.values_mut().find(|v| v.has_track()) {
                other.hand_player_to(&mut view);
            }
        }
        self.lists.views.insert(peer_id, view);
    }

    /// Brings the player to the main window, before the account of the windows is left.
    fn bring_player_home(&mut self, main: &mut HistoryWidget) {
        self.let_player_follow(main, true);
    }

    /// Every player of these windows and of the `main` one.
    pub(super) fn each_player(
        &mut self,
        main: &mut HistoryWidget,
        mut change: impl FnMut(&mut AudioPlayerBar),
    ) {
        change(main.media_runtime_mut().audio_player_bar_mut());
        for view in self.lists.views.values_mut() {
            change(view.media_runtime_mut().audio_player_bar_mut());
        }
    }

    /// The player, when it is in a separate window.
    fn player_bar_mut(&mut self) -> Option<&mut AudioPlayerBar> {
        let mut views = self.lists.views.values_mut();
        let view = views.find(|view| view.has_track())?;
        Some(view.media_runtime_mut().audio_player_bar_mut())
    }
}

impl WindowController {
    pub(super) fn let_player_follow(&mut self, ctx: &egui::Context) {
        // The next song may be started in any window: it sounds as this one does.
        let sound = self.player_bar_mut().sound();
        self.with_windows_and_main(|windows, main| {
            windows.each_player(main, |bar| bar.set_sound(sound));
        });
        // Not while a slider is dragged: this is written to the disk.
        if !ctx.input(|i| i.pointer.any_down()) {
            self.main_widget_mut().keep_sound(sound);
        }
        let is_in_front = ctx.input(|i| i.focused);
        self.with_windows_and_main(|windows, main| windows.let_player_follow(main, is_in_front));
    }

    /// Before the lock is shown: the system keeps no name of a song or a sender
    /// (`SystemMediaControlsManager`, `passcodeLockValue`), and a voice message is not read out to
    /// whoever is there now. Music goes on.
    pub(super) fn lock_player(&mut self) {
        self.with_windows_and_main(SavedWindowsManager::bring_player_home);
        let bar = self.main_widget_mut().audio_player_bar_mut();
        bar.player_mut().pause(AudioType::Voice);
        bar.hide_from_system();
    }

    /// Music goes on to the next song under the lock, where no bar is drawn.
    pub(super) fn follow_locked_player(&mut self, ctx: &egui::Context) {
        let bar = self.main_widget_mut().audio_player_bar_mut();
        bar.settle();
        if bar.player().has_track() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    /// A call begins or ends: what sounds waits for its end (`Instance::pauseOnCall`).
    pub fn set_in_call(&mut self, in_call: bool) {
        self.with_windows_and_main(|windows, main| {
            windows.each_player(main, |bar| {
                if let Err(error) = bar.player_mut().set_in_call(in_call) {
                    tracing::warn!(%error, "the player did not go on after a call");
                }
            });
        });
        self.media_overlay_mut().set_in_call(in_call);
    }

    /// Opens the message of the player that was clicked: it can be of another account
    /// (`_player->entity()->setShowItemCallback`).
    pub(super) fn open_player_click(&mut self) {
        let mut clicked = None;
        self.with_windows_and_main(|windows, _| {
            let mut views = windows.lists.views.values_mut();
            clicked = views.find_map(|view| {
                let id = view.take_player_click()?;
                Some((view.media_runtime().account_of_message(id), id))
            });
        });
        match clicked {
            Some((Some(account), id)) => self.main_widget_mut().set_player_click(account, id),
            Some((None, id)) => {
                if let Ok(msg_id) = i32::try_from(id.msg.0) {
                    let peer_id = PeerId(id.peer.0);
                    self.open_chat_from_notification(peer_id, MsgId(0), MsgId(msg_id), None, None);
                }
            }
            None => {}
        }
        if let Some((account, _)) = self.main_widget().player_click() {
            self.request_account(account);
        }
    }

    /// The player, wherever it is.
    pub fn player_bar_mut(&mut self) -> &mut AudioPlayerBar {
        if self.main_widget().history().has_track() {
            return self.main_widget_mut().audio_player_bar_mut();
        }
        if self
            .shell_extras_mut()
            .saved_windows
            .player_bar_mut()
            .is_none()
        {
            return self.main_widget_mut().audio_player_bar_mut();
        }
        self.shell_extras_mut()
            .saved_windows
            .player_bar_mut()
            .expect("just seen")
    }

    /// The window goes from the account `from` to `to`, that of `next`: what plays goes along.
    pub fn carry_player_to(&mut self, next: &mut Self, (from, to): (i32, i32)) {
        self.with_windows_and_main(SavedWindowsManager::bring_player_home);
        let clicked = self.main_widget_mut().take_player_click();
        self.with_main_and_backend(|main, backend| {
            let next = next.main_widget_mut().history_mut();
            main.carry_player_to(next, (from, to), backend);
        });
        if let Some((account, message)) = clicked
            && account == to
            && let Ok(msg_id) = i32::try_from(message.msg.0)
        {
            let peer_id = PeerId(message.peer.0);
            next.open_chat_from_notification(peer_id, MsgId(0), MsgId(msg_id), None, None);
        }
    }

    /// Messages of `account` were deleted: what plays of them stops, in whichever chat or window,
    /// and whether the chat is open or not. `own` is the account of this window.
    pub fn stop_deleted(&mut self, own: i32, account: i32, deleted: &[(PeerId, MsgId)]) {
        if deleted.is_empty() {
            return;
        }
        let deleted: std::collections::HashSet<_> = deleted.iter().copied().collect();
        let own_deleted = own == account;
        if own_deleted
            && let Some(pip) = self.pip_message()
            && deleted.contains(&pip)
        {
            self.close_pip();
        }
        self.with_main_and_backend(|main, backend| {
            stop_deleted_in(main, own, account, &deleted, backend);
        });
        let mut views = std::mem::take(&mut self.shell_extras_mut().saved_windows.lists.views);
        self.with_main_and_backend(|_, backend| {
            for view in views.values_mut() {
                stop_deleted_in(view, own, account, &deleted, backend);
            }
        });
        self.shell_extras_mut().saved_windows.lists.views = views;
    }

    /// `account` is gone, and so is what plays of it.
    pub fn stop_player_of(&mut self, account: i32) {
        self.with_windows_and_main(SavedWindowsManager::bring_player_home);
        let main = self.main_widget_mut().history_mut();
        if main.media_runtime().visiting_account() == Some(account) {
            main.stop_player();
        }
    }
}

fn stop_deleted_in(
    view: &mut HistoryWidget,
    own: i32,
    account: i32,
    deleted: &std::collections::HashSet<(PeerId, MsgId)>,
    backend: &dyn tg_app_core::history::backend::HistoryBackend,
) {
    let runtime = view.media_runtime_mut();
    runtime.stop_deleted_of(|visiting, id| {
        let Ok(msg_id) = i32::try_from(id.msg.0) else {
            return false;
        };
        let shown = (PeerId(id.peer.0), MsgId(msg_id));
        match visiting {
            Some(of) => of == account && deleted.contains(&shown),
            // A message of the old group has another number in the supergroup.
            None => own == account && deleted.contains(&backend.message_home(shown.0, shown.1)),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::chat_preview::SavedChatWindow;

    const SONG: MsgId = MsgId(5);

    fn play(view: &mut HistoryWidget, peer_id: PeerId, id: MsgId) {
        let runtime = view.media_runtime_mut();
        runtime.toggle_or_seek_music(peer_id, id, &file(), None);
        assert!(view.has_track());
    }

    fn file() -> tg_app_core::history::backend::DocumentAttachment {
        tg_app_core::history::backend::DocumentAttachment {
            file_name: "Synth Ensemble - Nocturne.wav".to_owned(),
            size_bytes: 1_900_000,
            mime_type: "audio/x-wav".to_owned(),
            thumb_rgb: None,
        }
    }

    #[test]
    fn the_player_is_with_the_window_in_front() {
        let (chat, other) = (PeerId::from_user(77), PeerId::from_user(78));
        let mut windows = SavedWindowsManager::new();
        for peer_id in [chat, other] {
            let window = SavedChatWindow::new(peer_id, "Design Team");
            windows.lists.of(&window);
            windows.open_window(window);
        }
        let mut main = HistoryWidget::default();
        let has = |windows: &SavedWindowsManager, peer_id: PeerId| {
            windows.lists.views[&peer_id.0].has_track()
        };
        play(&mut main, chat, SONG);

        // No window has the focus: it stays.
        windows.let_player_follow(&mut main, false);
        assert!(main.has_track() && windows.player_bar_mut().is_none());
        windows.lists.front = Some(chat.0);
        windows.let_player_follow(&mut main, false);
        assert!(!main.has_track() && has(&windows, chat));
        assert!(windows.player_bar_mut().is_some());
        windows.lists.front = Some(other.0);
        windows.let_player_follow(&mut main, false);
        assert!(!has(&windows, chat) && has(&windows, other));

        // Another song is started in a window that has not the focus yet: only that one sounds.
        let view = windows.lists.views.get_mut(&chat.0).expect("view");
        play(view, chat, MsgId(6));
        windows.lists.front = Some(chat.0);
        windows.let_player_follow(&mut main, false);
        assert!(has(&windows, chat) && !has(&windows, other) && !main.has_track());

        // The window closes, and the song goes on in the main one.
        assert!(windows.close_window(chat));
        windows.let_player_follow(&mut main, false);
        assert!(main.has_track() && main.media_runtime().audio_player_bar().is_visible());
        assert!(!has(&windows, chat));
    }
}
