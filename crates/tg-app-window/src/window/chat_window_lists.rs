//! The messages of the separate chat windows and of the chat preview: the list of the chat view
//! (`SeparateType::Chat` shows a whole `HistoryWidget`, `HistoryView::ChatPreview` a `ListWidget`),
//! each with an owner of its own. Several lists can show one chat; none takes updates away from
//! another (`HistoryBackend::place_now`).

use std::collections::HashMap;
use std::sync::Arc;

use egui::{Rect, Sense, Ui};
use tg_app_core::history::backend::{FinishedSubmit, HistoryBackend, SendPlace};
use tg_app_core::history::sections_model::ThreadKey;
use tg_app_core::info::backend::SavedMusicTrack;
use tg_app_core::media::backend::MediaBackend;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_core::user_error::UserFacingError;
use tg_app_history::history::file_entry::FileSources;
use tg_app_history::history::place_list::{PlaceList, PlaceLook};
use tg_app_history::history::{HistoryAction, HistoryWidget};
use tg_app_settings::settings::shortcuts::KeyChord;

use super::chat_preview::{SavedChatWindow, SavedWindowsManager};
use super::field_helpers::FieldHelpers;

/// What a window shows.
fn place_of(window: &SavedChatWindow) -> SendPlace {
    let peer_id = PeerId(window.peer_id);
    if window.topic_root_id == 0 {
        return SendPlace::chat(peer_id);
    }
    SendPlace::thread(ThreadKey::Topic {
        peer_id,
        topic_root_id: MsgId(window.topic_root_id),
    })
}

/// The lists of the open windows, by chat.
#[derive(Debug, Default)]
pub(super) struct WindowLists {
    pub(super) views: HashMap<i64, Box<HistoryWidget>>,
    /// The window that has the focus.
    pub(super) front: Option<i64>,
    /// The panel and the suggestions of each window.
    helpers: HashMap<i64, FieldHelpers>,
    files: Option<Arc<dyn FileSources>>,
    /// Notes to show in the main window.
    notes: Vec<String>,
    asked: Vec<HistoryAction>,
    /// Windows that close once their recording may be thrown away.
    closing: std::collections::HashSet<i64>,
    /// The person said that a recording stays.
    kept_recording: bool,
    /// Keys pressed in a window.
    pressed: Vec<(i64, KeyChord)>,
    errors: Vec<UserFacingError>,
}

impl WindowLists {
    /// The views of all windows.
    pub(super) fn views_mut(&mut self) -> impl Iterator<Item = &mut HistoryWidget> {
        self.views.values_mut().map(|view| &mut **view)
    }

    /// The view of the window of `peer_id`, when there is one.
    pub(super) fn view_of(&mut self, peer_id: PeerId) -> Option<&mut HistoryWidget> {
        self.views.get_mut(&peer_id.0).map(|view| &mut **view)
    }

    /// The view of `window`, made on first use.
    pub(super) fn of(&mut self, window: &SavedChatWindow) -> &mut HistoryWidget {
        self.views.entry(window.peer_id).or_insert_with(|| {
            let mut view = Box::<HistoryWidget>::default();
            view.set_separate_window();
            view.set_file_sources(self.files.clone());
            view
        })
    }

    #[cfg(test)]
    pub(super) fn get(&mut self, peer_id: i64) -> Option<&mut HistoryWidget> {
        self.views.get_mut(&peer_id).map(|view| &mut **view)
    }

    /// Lets go of the lists of closed windows.
    pub(super) fn keep_only(&mut self, open: &[SavedChatWindow], backend: &mut dyn HistoryBackend) {
        self.views.retain(|peer_id, view| {
            let stays = open.iter().any(|window| window.peer_id == *peer_id);
            if !stays {
                view.leave_place(backend);
            }
            stays
        });
        self.helpers
            .retain(|peer_id, _| open.iter().any(|window| window.peer_id == *peer_id));
    }

    pub(super) fn save_drafts(&mut self, backend: &mut dyn HistoryBackend) {
        for view in self.views.values_mut() {
            view.save_open_draft(backend);
        }
    }

    pub(super) fn set_file_sources(&mut self, sources: Option<Arc<dyn FileSources>>) {
        for view in self.views.values_mut() {
            view.set_file_sources(sources.clone());
        }
        self.files = sources;
    }

    /// The panel with emoji, stickers and GIFs, and the suggestions over the field of `window`.
    pub(super) fn show_helpers(
        &mut self,
        ui: &Ui,
        window: &SavedChatWindow,
        asked: Option<&HistoryAction>,
        look: &PlaceLook<'_>,
        backend: &mut dyn HistoryBackend,
    ) {
        let Some(view) = self.views.get_mut(&window.peer_id) else {
            return;
        };
        let helpers = self.helpers.entry(window.peer_id).or_default();
        if matches!(asked, Some(HistoryAction::ToggleEmojiPanel(_))) {
            helpers.toggle_panel(ui.input(|i| i.time));
        }
        let notes = helpers.show(ui.ctx(), view, look.palette, backend);
        self.notes.extend(notes);
    }

    /// The keys for the suggestions over the field of `window`, before the field is drawn.
    pub(super) fn take_suggestion_keys(
        &mut self,
        ui: &Ui,
        window: &SavedChatWindow,
        backend: &mut dyn HistoryBackend,
    ) {
        if let Some(view) = self.views.get_mut(&window.peer_id) {
            let helpers = self.helpers.entry(window.peer_id).or_default();
            self.notes
                .extend(helpers.take_keys(ui.ctx(), view, backend));
        }
    }

    /// Whether `window` can close now. With a recording in it that is asked first
    /// (`Window::Controller` closes its section with `preventsClose`).
    pub(super) fn may_close(&mut self, window: &SavedChatWindow) -> bool {
        let asks = self.of(window).ask_to_discard();
        if asks {
            self.closing.insert(window.peer_id);
        }
        !asks
    }

    /// Shows the question about a recording in `window`; `true` when the window closes now.
    pub(super) fn ask_about_recording(
        &mut self,
        ui: &mut Ui,
        window: &SavedChatWindow,
        look: &PlaceLook<'_>,
        backend: &mut dyn HistoryBackend,
    ) -> bool {
        let Some(view) = self.views.get_mut(&window.peer_id) else {
            return false;
        };
        let Some(gone) = view.show_discard_box(ui, look.palette, backend) else {
            return false;
        };
        self.kept_recording |= !gone;
        self.closing.remove(&window.peer_id) && gone
    }

    /// The keys of `window`: Escape ends what was begun in it, one thing at a time; the rest are
    /// the shortcuts of the application.
    pub(super) fn take_keys(&mut self, ui: &Ui, window: &SavedChatWindow) {
        if ui.input(|i| i.focused) {
            self.front = Some(window.peer_id);
        } else {
            self.front.take_if(|peer_id| *peer_id == window.peer_id);
        }
        let chords = super::shortcuts_wiring::collect_pressed_chords(ui.ctx());
        self.pressed
            .extend(chords.into_iter().map(|chord| (window.peer_id, chord)));
        if !tg_ui::over::window_back(ui.ctx()) {
            return;
        }
        let now_secs = ui.input(|i| i.time);
        if self.of(window).escape_selection(ui.ctx()) {
            return;
        }
        let helpers = self.helpers.entry(window.peer_id).or_default();
        if helpers.escape(now_secs) {
            return;
        }
        let view = self.of(window);
        // The send files box takes Escape itself.
        if !view.close_view_once() && !view.is_attach_box_open() {
            view.escape_in_place();
        }
    }

    /// Shows the messages and the field of `window` in `rect`; `whole` is the window.
    pub(super) fn show(
        view: &mut HistoryWidget,
        ui: &mut Ui,
        (whole, rect): (Rect, Rect),
        window: &SavedChatWindow,
        look: &PlaceLook<'_>,
        backend: &mut dyn HistoryBackend,
    ) -> Option<HistoryAction> {
        view.inner_mut().set_marking_as_read(
            tg_app_history::history::marking_read::window_marking_as_read(
                ui.ctx(),
                tg_ui::over::is_covered(ui.ctx()),
            ),
        );
        let rect = view.show_player_bar(ui, rect, look.palette, &*backend);
        view.show_place(ui, whole, rect, place_of(window), look, backend)
    }

    pub(super) fn note(&mut self, peer_id: i64, asked: Option<HistoryAction>) {
        let music = matches!(asked, Some(HistoryAction::OpenMusicAttach(_)));
        for (other, view) in &mut self.views {
            if music && *other != peer_id {
                view.forget_music();
            }
        }
        // The panel is that of the window, and the main window has nothing to mark as read.
        self.asked.extend(asked.filter(|asked| {
            !matches!(
                asked,
                HistoryAction::ToggleEmojiPanel(_) | HistoryAction::SendMessage { .. }
            )
        }));
        if let Some(view) = self.views.get_mut(&peer_id) {
            self.errors.extend(view.take_user_errors());
        }
    }
}

impl SavedWindowsManager {
    /// Makes the lists of new windows ready: their sound, and the preferences of the main view.
    pub fn prepare_lists(
        &mut self,
        main: &HistoryWidget,
        media: &dyn MediaBackend,
        hardware_audio: bool,
    ) {
        for window in &self.open {
            let new = !self.lists.views.contains_key(&window.peer_id);
            let view = self.lists.of(window);
            if new {
                view.media_runtime_mut()
                    .attach_shared_media_backend(media, hardware_audio);
                view.set_is_premium(main.is_premium());
            }
            view.inner_mut().share_settings_of(main.inner());
            view.set_is_premium(main.is_premium());
            view.share_field_settings_of(main);
        }
    }

    /// The chats of the windows whose new messages are seen at once.
    pub(super) fn chats_read_now(&self) -> Vec<(PeerId, MsgId)> {
        let read = self.open.iter().filter(|window| {
            let view = self.lists.views.get(&window.peer_id);
            view.is_some_and(|view| view.list().reads_new_messages())
        });
        read.map(|window| (PeerId(window.peer_id), MsgId(window.topic_root_id)))
            .collect()
    }

    /// What was clicked in the lists and is done by the main window: links, media, profiles.
    pub fn take_asked(&mut self) -> Vec<HistoryAction> {
        std::mem::take(&mut self.lists.asked)
    }

    /// Whether the settings of the sticker and emoji sets were asked for in a window.
    pub fn take_settings_asked(&mut self) -> bool {
        let mut asked = false;
        for helpers in self.lists.helpers.values_mut() {
            asked |= helpers.take_settings_asked();
        }
        asked
    }

    /// Notes to show.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lists.notes)
    }

    /// Asks whether the recordings in the windows can go; `false` when there are none.
    pub fn ask_to_discard(&mut self) -> bool {
        let mut asks = false;
        for view in self.lists.views.values_mut() {
            asks |= view.ask_to_discard();
        }
        asks
    }

    /// The windows go out of sight with their account.
    pub fn pause_recordings(&mut self) {
        for view in self.lists.views.values_mut() {
            view.pause_recording();
        }
    }

    /// Whether the person said since the last call that a recording stays.
    pub fn take_kept_recording(&mut self) -> bool {
        std::mem::take(&mut self.lists.kept_recording)
    }

    /// Keys pressed in the windows since the last call, with the chat of the window.
    pub(super) fn take_pressed(&mut self) -> Vec<(i64, KeyChord)> {
        std::mem::take(&mut self.lists.pressed)
    }

    /// The view of a window whose field can be written in.
    pub(super) fn field_of(&mut self, peer_id: i64) -> Option<&mut HistoryWidget> {
        let view = self.lists.views.get_mut(&peer_id)?;
        view.is_field_shown().then_some(&mut **view)
    }

    /// The box with the music was opened from a window.
    #[must_use]
    pub fn wants_music(&self) -> bool {
        self.lists.views.values().any(|view| view.wants_music())
    }

    /// Music was chosen in the box a window asked for.
    pub fn send_music(
        &mut self,
        tracks: Vec<SavedMusicTrack>,
        backend: &mut dyn HistoryBackend,
        now_secs: f64,
    ) -> bool {
        let views = self.lists.views.values_mut();
        let mut asked_from = views.filter(|view| view.wants_music());
        asked_from
            .next()
            .is_some_and(|view| view.send_music(tracks, backend, now_secs))
    }

    /// Refusals to show.
    pub fn take_errors(&mut self) -> Vec<UserFacingError> {
        std::mem::take(&mut self.lists.errors)
    }

    /// The server answered an edit; it may be one made in a window.
    pub fn edit_answered(&mut self, finished: &FinishedSubmit) {
        for view in self.lists.views.values_mut() {
            view.submit_answered_elsewhere(finished);
        }
    }

    /// The list of a window (tests).
    #[must_use]
    pub fn list_of(&self, peer_id: PeerId) -> Option<&HistoryWidget> {
        self.lists.views.get(&peer_id.0).map(|view| &**view)
    }
}

/// The messages in the chat preview: they can be scrolled, a click opens the chat, and nothing
/// is marked as read (`HistoryView::Item` in `history_view_chat_preview.cpp`).
#[derive(Debug)]
pub(super) struct PreviewList(PlaceList);

impl PreviewList {
    pub(super) fn new(peer_id: PeerId, backend: &dyn HistoryBackend) -> Self {
        let place = SendPlace::chat(peer_id);
        backend.set_place_open(place, true);
        let mut list = PlaceList::new(place);
        list.inner_mut().set_marking_as_read(false);
        Self(list)
    }

    pub(super) fn close(self, backend: &dyn HistoryBackend) {
        let place = SendPlace::chat(self.0.inner().peer_id());
        backend.set_place_open(self.0.inner().place().unwrap_or(place), false);
    }

    /// Paints the list; `true` when it was clicked.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        look: &PlaceLook<'_>,
        backend: &mut dyn HistoryBackend,
    ) -> bool {
        self.0.show_only(ui, rect, "No messages yet", look, backend);
        // Over the list: buttons, links and menus of the messages do nothing here.
        let over = ui.interact(
            rect,
            ui.scope_id().with("chat_preview_over"),
            Sense::click(),
        );
        over.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "Open the previewed chat")
        });
        over.clicked()
    }

    #[cfg(test)]
    pub(super) const fn list(&self) -> &PlaceList {
        &self.0
    }
}

#[cfg(test)]
pub(super) mod tests {
    use egui::{Modifiers, PointerButton, Pos2, Vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use tg_app_core::core_types::dto::inline_media::{InlineMediaDescriptor, PhotoLoadState};
    use tg_app_core::history::backend::{
        HistoryMedia, HistoryMessage, HistoryPeerInfo, PhotoAttachment, ReplyHeader,
    };
    use tg_app_core::stand_in::theme::Palette;
    use tg_app_core::stand_in::types::{PeerKind, PeerSummary};
    use tg_app_history::history::mock::MockHistoryStore;
    use tg_text::TextWithEntities;

    use super::*;
    use tg_app_history::history::sections_ui::HistorySectionKind;

    const PHOTO: MsgId = MsgId(12);
    const OWN: MsgId = MsgId(14);

    fn message(peer_id: PeerId, id: i32, text: &str) -> HistoryMessage {
        HistoryMessage {
            id: MsgId(id),
            peer_id,
            from_id: peer_id,
            sender_name: "Lead".to_owned(),
            date_unix: 1_795_300_000 + id * 60,
            text: TextWithEntities::simple(text),
            is_read: true,
            ..HistoryMessage::default()
        }
    }

    fn picture() -> Vec<u8> {
        let picture = image::RgbaImage::from_fn(160, 100, |x, y| {
            image::Rgba([40 + x as u8, 90 + y as u8, 200, 255])
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        picture
            .write_to(&mut bytes, image::ImageFormat::Png)
            .expect("encode");
        bytes.into_inner()
    }

    /// A chat with four messages, one of them a photo and one an answer, and three unread.
    pub(in crate::window) fn chat_with_contents(peer_id: PeerId) -> MockHistoryStore {
        let mut store = MockHistoryStore::new();
        let mut info = HistoryPeerInfo::from_summary(PeerSummary {
            id: peer_id,
            kind: PeerKind::User,
            title: "Design Team".to_owned(),
            initials: "DT".to_owned(),
            avatar_rgb: [90, 120, 200],
            can_send: true,
            is_saved_messages: false,
            status: String::new(),
            username: None,
            phone_or_link: None,
            about: String::new(),
            muted: false,
        });
        info.unread_count = 3;
        store.register_peer(info);
        let mut photo = message(peer_id, PHOTO.0, "");
        photo.media = Some(HistoryMedia::Photo(PhotoAttachment {
            width: 640,
            height: 400,
            stripped_thumb: None,
            fallback_rgb: ([0x60, 0xA0, 0xDC], [0x48, 0x84, 0x50]),
            file_name: "grid.png".to_owned(),
            size_bytes: 1_000,
        }));
        store.set_media_descriptor(
            peer_id,
            PHOTO,
            InlineMediaDescriptor {
                photo_load: Some(PhotoLoadState::Ready {
                    bytes: picture().into(),
                }),
                ..InlineMediaDescriptor::default()
            },
        );
        let mut answer = message(peer_id, 13, "Updated the icon grid");
        answer.reply = Some(ReplyHeader {
            reply_to_msg_id: MsgId(11),
            author_name: "Lead".to_owned(),
            author_color_id: 2,
            author_accent: None,
            preview_text: "First draft".to_owned(),
            preview_thumb_rgb: None,
            preview_thumb: None,
            preview_colored_len: 0,
            preview_spoilers: Vec::new(),
            preview_italic: false,
            quote_text: None,
        });
        let mut own = message(peer_id, OWN.0, "Looks great!");
        own.outgoing = true;
        own.from_id = PeerId(1);
        for m in [message(peer_id, 11, "First draft"), photo, answer, own] {
            store.push_message(peer_id, m);
        }
        store
    }

    type Stage = (SavedWindowsManager, MockHistoryStore);

    fn stage(peer_id: PeerId, wgpu: bool) -> Harness<'static, Stage> {
        let mut windows = SavedWindowsManager::new();
        let mut window = SavedChatWindow::new(peer_id, "Design Team");
        window.height = 720.0;
        windows.open_window(window);
        let mut builder = Harness::builder()
            .with_size(Vec2::new(620.0, 860.0))
            .with_step_dt(0.05)
            .allow_missing_glyphs()
            .with_accessibility_check(false);
        if wgpu {
            builder = builder.renderer(tg_test_support::serialized_wgpu_renderer());
        }
        let mut harness = builder
            .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
            .build_ui_state(
                |ui, (windows, store): &mut Stage| {
                    let _ = windows.show_viewports(ui.ctx(), &Palette::day(), false, store);
                },
                (windows, chat_with_contents(peer_id)),
            );
        settle(&mut harness);
        harness
    }

    fn settle(harness: &mut Harness<'static, Stage>) {
        for _ in 0..16 {
            harness.step();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn click(harness: &mut Harness<'static, Stage>, pos: Pos2, button: PointerButton) {
        harness.event(egui::Event::PointerMoved(pos));
        harness.step();
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            });
            harness.step();
        }
        settle(harness);
    }

    fn list<'a>(
        harness: &'a Harness<'static, Stage>,
        peer_id: PeerId,
    ) -> &'a tg_app_history::history::inner::HistoryInnerWidget {
        let view = harness.state().0.list_of(peer_id);
        view.expect("a list").list()
    }

    fn menu(harness: &mut Harness<'static, Stage>, peer_id: PeerId, id: MsgId, item: &str) {
        let bubble = list(harness, peer_id)
            .last_painted_bubble_rect(id)
            .expect("on screen");
        let pos = bubble.left_bottom() + Vec2::new(20.0, -8.0);
        click(harness, pos, PointerButton::Secondary);
        harness.get_by_label(item).click();
        settle(harness);
    }

    fn type_and_send(harness: &mut Harness<'static, Stage>, text: &str) {
        harness
            .get_by_role(egui::accesskit::Role::MultilineTextInput)
            .click();
        harness.step();
        harness.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
        harness.event(egui::Event::Text(text.to_owned()));
        harness.step();
        harness.step();
        let editing = harness.query_by_label("Save edit").is_some();
        let send = if editing { "Save edit" } else { "Send" };
        harness.get_by_label(send).click();
        settle(harness);
    }

    fn all_of(harness: &Harness<'static, Stage>, peer_id: PeerId) -> Vec<HistoryMessage> {
        let store = &harness.state().1;
        store
            .load_slice_around(peer_id, MsgId::SHOW_AT_END, 50, 0)
            .messages
    }

    #[test]
    fn the_field_of_a_window_has_the_keyboard() {
        let peer = PeerId::from_user(77);
        let mut harness = stage(peer, false);
        let write = |harness: &mut Harness<'static, Stage>, text: &str| {
            harness.event(egui::Event::Text(text.to_owned()));
            harness.step();
            let view = harness.state_mut().0.field_of(peer.0).expect("a field");
            view.compose_mut().text.clone()
        };
        // The others learn that one types when one does.
        assert!(harness.state().1.typing_log().is_empty());
        assert_eq!(write(&mut harness, "a"), "a");
        assert_eq!(harness.state().1.typing_log().len(), 1);
        // After an answer was chosen, and after a click among the messages.
        menu(&mut harness, peer, OWN, "Reply");
        assert_eq!(write(&mut harness, "b"), "ab");
        let bubble = list(&harness, peer).last_painted_bubble_rect(OWN);
        let beside = Pos2::new(24.0, bubble.expect("on screen").center().y);
        click(&mut harness, beside, PointerButton::Primary);
        assert_eq!(write(&mut harness, "c"), "abc");
    }

    #[test]
    fn a_window_shows_the_chat_and_works_like_it() {
        let peer = PeerId::from_user(77);
        let mut harness = stage(peer, false);
        assert_eq!(list(&harness, peer).messages().len(), 4);
        let runtime = list(&harness, peer).media_runtime();
        assert!(runtime.decoded_photo_size(PHOTO).is_some());
        let photo = list(&harness, peer).last_painted_bubble_rect(PHOTO);
        click(
            &mut harness,
            photo.expect("shown").center(),
            PointerButton::Primary,
        );
        let asked = harness.state_mut().0.take_asked();
        assert!(
            asked.iter().any(|a| matches!(
                a,
                HistoryAction::OpenMedia { peer_id, msg_id: PHOTO, .. } if *peer_id == peer
            )),
            "{asked:?}"
        );

        // A message that comes while the window is open.
        let new = message(peer, 15, "One more thing");
        harness.state_mut().1.push_message(peer, new);
        settle(&mut harness);
        let last = list(&harness, peer).messages().last().map(|m| m.id);
        assert_eq!(last, Some(MsgId(15)));

        menu(&mut harness, peer, MsgId(15), "Reply");
        type_and_send(&mut harness, "Go on");
        let sent = all_of(&harness, peer).last().cloned().expect("sent");
        assert_eq!(sent.text.text, "Go on");
        assert_eq!(sent.reply.map(|r| r.reply_to_msg_id), Some(MsgId(15)));

        menu(&mut harness, peer, OWN, "Edit");
        let field = harness.get_by_role(egui::accesskit::Role::MultilineTextInput);
        assert_eq!(field.value().as_deref(), Some("Looks great!"));
        type_and_send(&mut harness, "Looks perfect");
        let edited = all_of(&harness, peer).into_iter().find(|m| m.id == OWN);
        assert_eq!(edited.expect("there").text.text, "Looks perfect");

        menu(&mut harness, peer, OWN, "Delete");
        harness
            .get_all_by_label("Delete")
            .last()
            .expect("the button")
            .click();
        settle(&mut harness);
        assert!(all_of(&harness, peer).iter().all(|m| m.id != OWN));
        assert!(list(&harness, peer).messages().iter().all(|m| m.id != OWN));
    }

    #[test]
    fn a_window_shows_what_is_sent_from_old_messages_and_leaves_comments_to_the_main_window() {
        let peer = PeerId::from_user(77);
        let mut harness = stage(peer, false);
        for id in 100..500 {
            harness
                .state_mut()
                .1
                .push_message(peer, message(peer, id, "More"));
        }
        settle(&mut harness);
        let (windows, store) = harness.state_mut();
        let view = windows.lists.get(peer.0).expect("the view");
        let of_window = view.list_mut();
        of_window.jump_to_message(MsgId(110), store, PeerKind::User, 0);
        settle(&mut harness);
        let shows = |h: &Harness<'static, Stage>, id: MsgId| {
            list(h, peer).messages().iter().any(|m| m.id == id)
        };
        assert!(!shows(&harness, MsgId(499)));
        type_and_send(&mut harness, "Back again");
        let sent = all_of(&harness, peer).last().expect("sent").id;
        assert!(shows(&harness, sent));

        let comments = HistorySectionKind::Replies {
            peer_id: peer,
            root_msg_id: OWN,
        };
        let view = harness.state_mut().0.lists.get(peer.0).expect("the view");
        view.open_section(comments);
        harness.step();
        let asked = harness.state_mut().0.take_asked();
        assert_eq!(asked, [HistoryAction::OpenSection(comments)]);
        assert!(shows(&harness, sent), "the window stays with its chat");
    }

    #[test]
    fn a_new_caption_from_a_window_closes_its_box_when_the_server_has_it() {
        let peer = PeerId::from_user(77);
        let mut harness = stage(peer, false);
        let mut own = all_of(&harness, peer)[1].clone();
        assert!(own.media.is_some());
        (own.id, own.outgoing) = (MsgId(16), true);
        own.text = TextWithEntities::simple("The new grid");
        let photo = own.id;
        harness.state_mut().1.push_message(peer, own);
        settle(&mut harness);
        menu(&mut harness, peer, photo, "Edit");
        let answer = |refused: bool| FinishedSubmit {
            peer_id: peer,
            msg_id: photo,
            kind: tg_app_core::history::backend::SubmitKind::Caption,
            sent: Vec::new(),
            message: None,
            error: refused.then(|| "RPC error 400: MESSAGE_ID_INVALID".to_owned()),
        };
        for refused in [true, false] {
            let windows = &mut harness.state_mut().0;
            let view = windows.lists.get(peer.0).expect("the view");
            assert!(view.wait_for_caption(), "the box is open");
            windows.edit_answered(&answer(refused));
            let view = windows.lists.get(peer.0).expect("the view");
            assert_eq!(view.is_caption_box_open(), refused);
        }
    }

    #[test]
    fn a_window_stays_with_its_topic_while_an_edit_is_in_its_field() {
        let peer = PeerId::from_user(77);
        let mut harness = stage(peer, false);
        let topic_of = |h: &Harness<'static, Stage>| h.state().0.open_windows()[0].topic_root_id;
        let store = &mut harness.state_mut().1;
        let topic = store.create_forum_topic(peer, "Finance".to_owned(), 0, None);
        let topic = topic.expect("a topic").root_id;
        let other = || SavedChatWindow::new(peer, "Finance").for_topic(topic);
        menu(&mut harness, peer, OWN, "Edit");
        harness.state_mut().0.open_window(other());
        assert_eq!(topic_of(&harness), 0, "the edit would be lost");
        let view = harness.state_mut().0.lists.get(peer.0).expect("the view");
        assert!(view.escape_in_place());
        harness.state_mut().0.open_window(other());
        assert_eq!(topic_of(&harness), topic.0);

        // Somebody deletes that topic: nothing is written to the chat instead of it.
        settle(&mut harness);
        assert_eq!(harness.state().0.open_windows().len(), 1);
        harness
            .state_mut()
            .1
            .delete_topic(peer, topic)
            .expect("deleted");
        settle(&mut harness);
        assert!(harness.state().0.open_windows().is_empty());
    }

    #[test]
    fn a_view_once_message_protects_the_window_it_is_open_in() {
        let peer = PeerId::from_user(77);
        let mut windows = SavedWindowsManager::new();
        windows.open_window(SavedChatWindow::new(peer, "Design Team"));
        let mut store = chat_with_contents(peer);
        let loading = InlineMediaDescriptor {
            voice_load: Some(tg_app_core::core_types::dto::inline_media::VoiceLoadState::NotLoaded),
            ..InlineMediaDescriptor::default()
        };
        store.set_media_descriptor(peer, MsgId(15), loading);
        let ctx = egui::Context::default();
        let mut frame = |windows: &mut SavedWindowsManager| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let _ = windows.show_viewports(ui.ctx(), &Palette::day(), false, &mut store);
            });
            out.textures_delta.clear();
            windows.open_windows()[0].protected
        };
        assert!(!frame(&mut windows));
        let mut voice = message(peer, 15, "");
        voice.media = Some(HistoryMedia::Voice(
            tg_app_core::history::backend::VoiceAttachment {
                duration_secs: 2,
                waveform_5bit: Vec::new(),
                size_bytes: 100,
                is_unread: true,
                transcription: None,
            },
        ));
        voice.extra.ttl_seconds = Some(i32::MAX);
        let view = windows.lists.get(peer.0).expect("the view");
        view.open_view_once(&voice, "Design Team");
        let _ = frame(&mut windows);
        let view = windows.lists.get(peer.0).expect("the view");
        let open = view.is_view_once_open();
        assert_eq!(windows.open_windows()[0].protected, open);
        assert!(open, "it is loading");
        let view = windows.lists.get(peer.0).expect("the view");
        view.close_view_once();
        let _ = frame(&mut windows);
        let _ = frame(&mut windows);
        assert!(!frame(&mut windows));
    }

    #[test]
    fn window_snapshot() {
        let dir = std::env::var_os("PLACES_SNAP_DIR").map(std::path::PathBuf::from);
        let mut harness = stage(PeerId::from_user(77), dir.is_some());
        if let Some(dir) = dir {
            std::fs::create_dir_all(&dir).expect("create snap dir");
            let picture = harness.render().expect("render");
            picture.save(dir.join("window_day.png")).expect("save");
        }
    }
}
