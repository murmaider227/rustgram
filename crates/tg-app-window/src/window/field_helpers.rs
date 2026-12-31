//! What belongs to a message field outside of it: the panel with emoji, stickers and GIFs, and the
//! list of suggestions over the field (`ChatHelpers::TabbedPanel`, `FieldAutocomplete`). What is
//! chosen goes out from the field on screen, into the place it belongs to. The main window and
//! each separate window have their own.

use egui::{Context, Key, Modifiers, Rect, Vec2};
use tg_app_core::history::backend::{HistoryBackend, SendPlace};
use tg_app_core::stand_in::theme::Palette;
use tg_app_history::history::HistoryWidget;
use tg_app_settings::chat_helpers::{
    AutocompleteAction, ChatHelpersEvent, FieldAutocompleteView, SelectorTab, TabbedPanel,
};
use tg_emoji::EmojiTextureCache;

/// Suggestions for the text of the field; returns a note to show.
pub(super) fn show_autocomplete(
    ctx: &Context,
    history: &mut HistoryWidget,
    autocomplete: &mut FieldAutocompleteView,
    emoji_cache: &mut EmojiTextureCache,
    palette: &Palette,
    backend: &mut dyn HistoryBackend,
) -> Option<String> {
    let now_secs = ctx.input(|i| i.time);
    let compose_rect = history.last_compose_rect();
    let compose = history.compose_mut();
    // The keys are for a box over the field.
    let covered = compose.covered || compose.is_quick_reply_popup_visible();
    if covered || !compose_rect.is_positive() {
        autocomplete.dismiss();
        return None;
    }
    let text = history.compose_mut().text.clone();
    let cursor = text.len();
    let helpers = backend.as_chat_helpers_backend_mut()?;
    autocomplete.update_from_input(&text, cursor, false, helpers);
    let action = autocomplete.show(
        ctx,
        compose_rect,
        &text,
        cursor,
        helpers,
        emoji_cache,
        palette,
    )?;
    let possible = tg_ui::premium_sold::premium_sold(ctx).possible;
    chosen(action, history, backend, now_secs, possible)
}

/// The keys that are for the suggestions, before the field gets them: Enter chooses and does not
/// send (`FieldAutocomplete::eventFilter`, `Ui::Emoji::SuggestionsController`). Stickers are only
/// chosen with the mouse: Enter sends their emoji.
pub(super) fn suggestion_keys(
    ctx: &Context,
    history: &mut HistoryWidget,
    autocomplete: &mut FieldAutocompleteView,
    backend: &mut dyn HistoryBackend,
) -> Option<String> {
    let has_keys =
        autocomplete.is_visible() && !autocomplete.shows_stickers() && history.field_has_keys(ctx);
    let compose = history.compose_mut();
    compose.suggestions_open = has_keys;
    // Ctrl+Enter sends, Shift+Enter breaks the line.
    if !has_keys || ctx.input(|i| i.modifiers.any()) {
        return None;
    }
    let text = compose.text.clone();
    let helpers = backend.as_chat_helpers_backend_mut()?;
    let action = autocomplete.handle_keyboard(ctx, &text, text.len(), helpers);
    ctx.input_mut(|i| {
        for key in [Key::Enter, Key::Tab, Key::ArrowUp, Key::ArrowDown] {
            i.consume_key(Modifiers::NONE, key);
        }
    });
    let possible = tg_ui::premium_sold::premium_sold(ctx).possible;
    chosen(action?, history, backend, ctx.input(|i| i.time), possible)
}

fn chosen(
    action: AutocompleteAction,
    history: &mut HistoryWidget,
    backend: &mut dyn HistoryBackend,
    now_secs: f64,
    premium_possible: bool,
) -> Option<String> {
    match action {
        AutocompleteAction::ReplaceText(ins) => {
            let compose = history.compose_mut();
            compose.text = ins.text;
            compose
                .draft_scheduler
                .mark_edited((now_secs.max(0.0) * 1000.0) as u64);
            compose.focus_requested = true;
        }
        AutocompleteAction::SendBotCommand { command, .. } => {
            history.send_suggested_command(command, backend, now_secs);
        }
        AutocompleteAction::SendSticker(document_id) => {
            history.send_suggested_sticker(document_id, backend, now_secs);
        }
        // `StickerToast`: where Premium is not sold nothing says that it is needed.
        AutocompleteAction::PremiumRequired(_) if !premium_possible => {}
        AutocompleteAction::PremiumRequired(_) => {
            return Some("Telegram Premium is required for this sticker".to_owned());
        }
    }
    None
}

/// Does what was chosen in the panel; returns a note to show.
pub(super) fn panel_event(
    event: ChatHelpersEvent,
    history: &mut HistoryWidget,
    panel: &mut TabbedPanel,
    docked: bool,
    backend: &mut dyn HistoryBackend,
    now_secs: f64,
) -> Option<String> {
    let sent = match event {
        ChatHelpersEvent::EmojiChosen { emoji } => {
            history.insert_emoji_from_panel(&emoji, (now_secs.max(0.0) * 1000.0) as u64);
            false
        }
        ChatHelpersEvent::CustomEmojiChosen {
            document_id,
            emoji,
            is_locked,
        } => {
            // `ShowPremiumPreviewBox(PremiumFeature::AnimatedEmoji)` where Premium is sold.
            let chat = history.field_place().thread.peer_id();
            let own = backend.peer_info(chat);
            if is_locked && !own.is_some_and(|info| info.summary.is_saved_messages) {
                return Some(tg_lang::tr::lng_animated_emoji_text().replace("**", ""));
            }
            let now_ms = (now_secs.max(0.0) * 1000.0) as u64;
            history.insert_custom_emoji_from_panel(&emoji, document_id, now_ms);
            false
        }
        ChatHelpersEvent::StickerChosen { document_id, .. } => {
            history.send_sticker(document_id, backend, now_secs)
        }
        ChatHelpersEvent::GifChosen { gif_id, title } => {
            history.send_gif(gif_id, &title, backend, now_secs)
        }
        ChatHelpersEvent::PremiumRequired { reason, .. } => return Some(reason),
        ChatHelpersEvent::StickerSetInstalled(_) => {
            return Some("Sticker pack installed".to_owned());
        }
        ChatHelpersEvent::StickerSetRemoved(_) => return Some("Sticker pack removed".to_owned()),
        ChatHelpersEvent::RecentStickersCleared => {
            return Some("Recent stickers cleared".to_owned());
        }
        ChatHelpersEvent::CloseRequested => {
            panel.hide_animated(now_secs);
            false
        }
    };
    if sent {
        history.compose_mut().focus_requested = true;
    }
    if sent && !docked {
        panel.hide_animated(now_secs);
    }
    None
}

/// The panel is over the button of the send files box: the right end is three buttons from its left
/// one (`updateEmojiPanelGeometry`).
pub(super) fn panel_anchor(compose_rect: Rect, files_button: Option<Rect>) -> Rect {
    files_button.map_or(compose_rect, |button| {
        Rect::from_min_size(button.min, Vec2::new(3.0 * button.width(), button.height()))
    })
}

/// Panel and suggestions of a separate window.
#[derive(Default)]
pub(super) struct FieldHelpers {
    panel: Option<TabbedPanel>,
    autocomplete: FieldAutocompleteView,
    emoji_cache: EmojiTextureCache,
    /// The panel is for the caption of files.
    for_files: bool,
    place: Option<SendPlace>,
    /// The gear of the panel was clicked.
    settings_asked: bool,
}

impl std::fmt::Debug for FieldHelpers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FieldHelpers")
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

impl FieldHelpers {
    /// Escape: closes the panel or the suggestions; `false` when neither is open.
    pub(super) fn escape(&mut self, now_secs: f64) -> bool {
        if let Some(panel) = &mut self.panel
            && panel.escape(now_secs)
        {
            return true;
        }
        let open = self.autocomplete.is_visible();
        if open {
            self.autocomplete.dismiss();
        }
        open
    }

    /// See [`suggestion_keys`].
    pub(super) fn take_keys(
        &mut self,
        ctx: &Context,
        history: &mut HistoryWidget,
        backend: &mut dyn HistoryBackend,
    ) -> Option<String> {
        suggestion_keys(ctx, history, &mut self.autocomplete, backend)
    }

    /// The emoji button of the field was pressed.
    pub(super) fn toggle_panel(&mut self, now_secs: f64) {
        self.panel
            .get_or_insert_with(TabbedPanel::new)
            .toggle_animated(now_secs);
    }

    /// Whether the settings of the sticker and emoji sets were asked for since the last call.
    pub(super) fn take_settings_asked(&mut self) -> bool {
        std::mem::take(&mut self.settings_asked)
    }

    /// Shows what is open over the window of `history`; returns notes to show.
    pub(super) fn show(
        &mut self,
        ctx: &Context,
        history: &mut HistoryWidget,
        palette: &Palette,
        backend: &mut dyn HistoryBackend,
    ) -> Vec<String> {
        let now_secs = ctx.input(|i| i.time);
        let mut notes = Vec::new();
        notes.extend(show_autocomplete(
            ctx,
            history,
            &mut self.autocomplete,
            &mut self.emoji_cache,
            palette,
            backend,
        ));
        let files_button = history.files_emoji_button();
        if history.take_files_emoji_pressed() {
            let panel = self.panel.get_or_insert_with(TabbedPanel::new);
            if self.for_files {
                panel.toggle_animated(now_secs);
            } else {
                self.for_files = true;
                panel.set_active_tab(SelectorTab::Emoji);
                panel.show_animated(now_secs);
            }
        }
        let Some(panel) = &mut self.panel else {
            return notes;
        };
        let place = Some(history.field_place());
        let other = self.place.is_some() && self.place != place;
        if other || (self.for_files && files_button.is_none()) {
            self.for_files = false;
            panel.hide_fast();
        }
        self.place = place;
        panel.selector_mut().set_emoji_only(self.for_files);
        history.set_files_emoji_panel_open(self.for_files && panel.is_open());
        history.set_emoji_panel_open(!self.for_files && panel.is_open());
        if !panel.is_rendered() {
            return notes;
        }
        let anchor = panel_anchor(history.last_compose_rect(), files_button);
        let mut events = Vec::new();
        if let Some(helpers) = backend.as_chat_helpers_backend_mut() {
            let cache = &mut self.emoji_cache;
            let _ = panel.show(ctx, anchor, helpers, cache, palette, |ev| events.push(ev));
        }
        if panel.take_sticker_settings_requested() {
            panel.hide_animated(now_secs);
            self.settings_asked = true;
        }
        if self.for_files {
            events.retain(|ev| {
                matches!(
                    ev,
                    ChatHelpersEvent::EmojiChosen { .. }
                        | ChatHelpersEvent::CustomEmojiChosen { .. }
                )
            });
            ctx.move_to_top(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("tg_tabbed_panel_area"),
            ));
        }
        for event in events {
            notes.extend(panel_event(event, history, panel, false, backend, now_secs));
        }
        notes
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::kittest::Queryable;
    use egui_kittest::{Harness, HarnessBuilder};
    use tg_app_core::core_types::session_ids::session_peers;
    use tg_app_core::core_types::window_types::{WINDOW_MIN_HEIGHT, WINDOW_MIN_WIDTH};
    use tg_app_core::history::sections_model::FORUM_GENERAL_TOPIC_ID;
    use tg_app_core::stand_in::settings::ShellSettings;
    use tg_app_core::stand_in::theme::ThemeMode;
    use tg_app_core::stand_in::types::{MsgId, PeerId};
    use tg_app_history::history::compose_boxes::CreatePollBoxState;
    use tg_app_history::history::sections_ui::HistorySectionKind;

    use super::*;
    use crate::mock_session::MockSession;
    use crate::window::chat_preview::{SavedChatWindow, SavedWindowsManager};
    use crate::window::controller::WindowController;

    type Window = Harness<'static, WindowController>;

    const BIG: Vec2 = Vec2::new(1024.0, 768.0);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Place {
        Topic,
        Comments,
        Saved,
        Direct,
        Scheduled,
    }

    const PLACES: [Place; 5] = [
        Place::Topic,
        Place::Comments,
        Place::Saved,
        Place::Direct,
        Place::Scheduled,
    ];

    impl Place {
        const fn chat(self) -> PeerId {
            match self {
                Self::Topic => session_peers::GROUP_CORE,
                Self::Comments | Self::Direct => session_peers::CHANNEL_DEV_LOG,
                Self::Saved => session_peers::SELF,
                Self::Scheduled => session_peers::USER_MIRA,
            }
        }
    }

    fn steps(window: &mut Window, count: usize) {
        for _ in 0..count {
            window.step();
        }
    }

    fn window(size: Vec2, night: bool, wgpu: bool) -> Window {
        let mut controller = WindowController::with_session(
            MockSession::new(true),
            ShellSettings::default(),
            std::env::temp_dir().join("rustgram_place_field_tests.json"),
        );
        if night {
            controller.toggle_night_mode();
        }
        let mut builder = HarnessBuilder::default()
            .with_size(size)
            .with_render_cursor(false)
            .allow_missing_glyphs()
            .with_accessibility_check(false);
        if wgpu {
            builder = builder.renderer(tg_test_support::serialized_wgpu_renderer());
        }
        let mut window = builder
            .with_context_setup(move |ctx| {
                tg_ui::fonts::register_tdesktop_fonts(ctx);
                // What the shell of the application does.
                ctx.set_visuals(if night {
                    Palette::night().to_egui_visuals(ThemeMode::Night)
                } else {
                    Palette::day().to_egui_visuals(ThemeMode::Day)
                });
            })
            .build_ui_state(
                |ui, window: &mut WindowController| window.show(ui),
                controller,
            );
        steps(&mut window, 4);
        window
    }

    /// The columns slide by the clock, not by frames.
    fn come_to_rest(window: &mut Window) {
        let mut still = 0;
        let mut last = Rect::NOTHING;
        for _ in 0..400 {
            window.step();
            std::thread::sleep(std::time::Duration::from_millis(5));
            let now = history(window).last_compose_rect();
            still = if now == last && now.is_positive() {
                still + 1
            } else {
                0
            };
            last = now;
            if still > 12 {
                return;
            }
        }
        panic!("the field never came to rest: {last}");
    }

    fn go_to(window: &mut Window, place: Place) {
        let peer_id = place.chat();
        window.state_mut().open_peer_history_from_shortcut(peer_id);
        steps(window, 6);
        let history = window.state_mut().main_widget_mut().history_mut();
        let section = match place {
            Place::Topic => HistorySectionKind::ForumTopicHistory {
                peer_id,
                topic_root_id: MsgId(201),
            },
            Place::Comments => HistorySectionKind::Replies {
                peer_id,
                root_msg_id: MsgId(301),
            },
            Place::Saved => HistorySectionKind::SavedSublistHistory {
                peer_id,
                sublist_peer_id: session_peers::USER_MIRA,
            },
            Place::Scheduled => HistorySectionKind::Scheduled {
                peer_id,
                topic_root_id: None,
            },
            Place::Direct => {
                history.open_monoforum_section(peer_id, "Rustgram Dev Log", true);
                steps(window, 6);
                let person = window.get_all_by_label("Mira Vance").last();
                person.expect("the person").click();
                come_to_rest(window);
                return;
            }
        };
        history.open_section(section);
        come_to_rest(window);
    }

    fn history(window: &Window) -> &HistoryWidget {
        window.state().main_widget().history()
    }

    fn messages(window: &Window) -> usize {
        history(window).list().messages().len()
    }

    /// Everything in the chat the place belongs to.
    fn in_chat(window: &Window, place: Place) -> usize {
        let page = HistoryBackend::load_slice_around(
            window.state().session_backend(),
            place.chat(),
            MsgId::SHOW_AT_END,
            200,
            0,
        );
        page.messages.len()
    }

    fn panel_rect(window: &Window) -> Option<Rect> {
        let id = egui::Id::unique("tg_tabbed_panel_area");
        let layer = egui::LayerId::new(egui::Order::Foreground, id);
        let shown = window.ctx.memory(|m| m.areas().is_visible(&layer));
        let rect = window.ctx.memory(|m| m.area_rect(id));
        rect.filter(|_| shown)
    }

    fn click(window: &mut Window, pos: egui::Pos2) {
        window.hover_at(pos);
        window.step();
        window.drag_at(pos);
        window.step();
        window.drop_at(pos);
        steps(window, 30);
    }

    fn open_panel(window: &mut Window) {
        window.get_by_label("Emoji, stickers and GIFs").click();
        steps(window, 30);
    }

    fn escape(window: &mut Window) {
        window.key_press(egui::Key::Escape);
        steps(window, 30);
    }

    /// Clicks through the real panel over the real field of each place.
    #[test]
    fn the_panel_writes_and_sends_into_the_place_on_screen() {
        for place in PLACES {
            let mut window = window(BIG, false, false);
            go_to(&mut window, place);
            assert!(history(&window).is_field_shown(), "{place:?}");
            open_panel(&mut window);
            let panel = panel_rect(&window).unwrap_or_else(|| panic!("{place:?}: no panel"));
            // Somewhere in the first rows is an emoji.
            click(&mut window, panel.min + Vec2::new(40.0, 110.0));
            let field = window.state_mut().main_widget_mut().history_mut();
            assert!(!field.compose_mut().text.is_empty(), "{place:?}");
            field.compose_mut().text.clear();

            let (there, chat) = (messages(&window), in_chat(&window, place));
            let panel = window.state_mut().main_widget_mut().tabbed_panel_mut();
            panel.set_active_tab(SelectorTab::Stickers);
            steps(&mut window, 20);
            let panel = panel_rect(&window).expect("still open");
            click(&mut window, panel.min + Vec2::new(60.0, 150.0));
            if place == Place::Scheduled {
                assert_eq!(messages(&window), there, "asks for the time first");
                window.get_by_label("Schedule").click();
                steps(&mut window, 30);
            }
            if matches!(place, Place::Saved | Place::Scheduled) {
                // The demo account shows neither list; the message says where it belongs.
                let page = HistoryBackend::load_slice_around(
                    window.state().session_backend(),
                    place.chat(),
                    MsgId::SHOW_AT_END,
                    1,
                    0,
                );
                let sent = &page.messages.last().expect("sent").extra;
                if place == Place::Saved {
                    assert_eq!(sent.saved_from_peer, Some(session_peers::USER_MIRA));
                } else {
                    assert!(sent.scheduled_date.is_some());
                }
            } else {
                assert_eq!(messages(&window), there + 1, "{place:?}: no sticker");
                assert_eq!(in_chat(&window, place), chat, "{place:?}: not in the chat");
            }
            assert_eq!(panel_rect(&window), None, "{place:?}: the panel closes");
        }
    }

    #[test]
    fn escape_closes_what_is_open_over_the_field_and_then_the_place() {
        for place in PLACES {
            let mut window = window(BIG, false, false);
            go_to(&mut window, place);
            let here = history(&window).field_place();
            open_panel(&mut window);
            escape(&mut window);
            assert_eq!(panel_rect(&window), None, "{place:?}");
            assert_eq!(history(&window).field_place(), here, "{place:?}");

            let widget = window.state_mut().main_widget_mut().history_mut();
            widget.open_create_poll_box(CreatePollBoxState::new());
            steps(&mut window, 4);
            escape(&mut window);
            assert_eq!(history(&window).field_place(), here, "{place:?}: the poll");
            escape(&mut window);
            assert_ne!(history(&window).field_place(), here, "{place:?}: now it");
        }
    }

    fn record(window: &mut Window) {
        window.get_by_label("Record voice message").click();
        steps(window, 4);
        assert!(history(window).has_recording());
    }

    fn question(window: &Window) -> bool {
        let text = tg_lang::tr::lng_record_lock_cancel_sure();
        window.query_by_label(&text).is_some()
    }

    /// Clicks a button of the question about the recording.
    fn answer(window: &mut Window, label: &str) {
        let button = window.get_all_by_label(label).last();
        button.expect("a button of the question").click();
        steps(window, 6);
    }

    /// Whatever leads away from a recording asks first, stays on "Cancel", and goes there on
    /// "Discard".
    #[test]
    fn a_recording_is_not_left_without_a_question() {
        type Way = (&'static str, fn(&mut WindowController));
        let ways: [Way; 5] = [
            ("another chat", |c| {
                c.open_peer_history_from_shortcut(session_peers::USER_SAM);
            }),
            ("back to the chat", |c| {
                let history = c.main_widget_mut().history_mut();
                history.close_section();
                history.close_monoforum_section();
            }),
            ("another place", |c| {
                let history = c.main_widget_mut().history_mut();
                history.close_monoforum_section();
                history.open_section(HistorySectionKind::Pinned {
                    peer_id: history.active_peer(),
                    topic_root_id: None,
                });
            }),
            ("statistics over the chat", |c| {
                let session = c.session_mut().expect("the session");
                let peer_id = session.active_peer();
                session.show_section(
                    crate::window::section::SectionMemento::Statistics {
                        peer_id,
                        screen: tg_app_info::statistics::StatisticsScreen::Channel,
                    },
                    crate::window::section::SectionShow::forward(),
                );
            }),
            ("the search", |c| {
                c.main_widget_mut().history_mut().open_chat_search();
            }),
        ];
        for place in [Place::Topic, Place::Direct] {
            for (name, leave) in ways {
                let mut window = window(BIG, false, false);
                go_to(&mut window, place);
                let here = history(&window).field_place();
                record(&mut window);
                leave(window.state_mut());
                steps(&mut window, 4);
                assert!(question(&window), "{place:?}, {name}: asks");
                assert_eq!(history(&window).field_place(), here, "{name}: still here");
                answer(&mut window, "Cancel");
                assert!(!question(&window), "{place:?}, {name}");
                assert_eq!(history(&window).field_place(), here, "{name}: stays");
                let compose = window.state_mut().main_widget_mut().history_mut();
                let voice = &compose.compose_mut().voice_recorder;
                assert!(voice.is_active() && !voice.is_paused(), "{name}: goes on");

                leave(window.state_mut());
                steps(&mut window, 4);
                answer(&mut window, "Discard");
                let state = window.state();
                assert!(!history(&window).has_recording(), "{place:?}, {name}");
                let session = state.session().expect("the session");
                let there = match name {
                    "another chat" => session.active_peer() == session_peers::USER_SAM,
                    "statistics over the chat" => session.main_section().is_some(),
                    "the search" => history(&window).is_chat_search_open(),
                    _ => history(&window).field_place() != here,
                };
                assert!(there, "{place:?}, {name}: goes there");
            }
        }
    }

    #[test]
    fn escape_asks_before_a_recording_goes_and_the_chat_stays() {
        let mut window = window(BIG, false, false);
        let chat = session_peers::USER_MIRA;
        window.state_mut().open_peer_history_from_shortcut(chat);
        come_to_rest(&mut window);
        record(&mut window);
        escape(&mut window);
        assert!(question(&window));
        escape(&mut window);
        assert!(!question(&window), "Escape is its Cancel");
        assert!(history(&window).has_recording());
        escape(&mut window);
        answer(&mut window, "Discard");
        assert!(!history(&window).has_recording());
        assert_eq!(history(&window).active_peer(), chat);
        let session = window.state().session().expect("the session");
        assert_eq!(session.active_peer(), chat);
    }

    #[test]
    fn another_account_waits_for_the_question() {
        let mut window = window(BIG, false, false);
        go_to(&mut window, Place::Topic);
        record(&mut window);
        let accounts = vec![
            crate::window::main_menu::MainMenuAccountItem::from_active_user(
                &window
                    .state()
                    .session_backend()
                    .current_user()
                    .cloned()
                    .expect("a user"),
                3,
            ),
        ];
        let state = window.state_mut();
        state.set_menu_accounts(accounts, 3);
        assert!(state.request_switch_account_by_index(0));
        assert_eq!(state.take_switch_account_request(), None);
        steps(&mut window, 2);
        assert!(question(&window));
        answer(&mut window, "Cancel");
        assert_eq!(window.state_mut().take_switch_account_request(), None);
        assert!(!question(&window), "the person stays");
        assert!(window.state_mut().request_switch_account_by_index(0));
        assert_eq!(window.state_mut().take_switch_account_request(), None);
        steps(&mut window, 2);
        answer(&mut window, "Discard");
        assert_eq!(window.state_mut().take_switch_account_request(), Some(3));
    }

    #[test]
    fn a_locked_application_records_nothing() {
        let mut window = window(BIG, false, false);
        go_to(&mut window, Place::Topic);
        record(&mut window);
        window.state_mut().lock_for_app_wide_passcode();
        steps(&mut window, 4);
        let history = window.state_mut().main_widget_mut().history_mut();
        assert!(history.compose_mut().voice_recorder.is_paused());
    }

    #[test]
    fn a_window_with_a_recording_asks_before_it_closes() {
        let mut harness = own_window(Vec2::new(620.0, 700.0), false, false);
        let step = |h: &mut Harness<'static, OwnWindow>, n: usize| {
            for _ in 0..n {
                h.step();
            }
        };
        harness.get_by_label("Record voice message").click();
        step(&mut harness, 6);
        harness.get_by_label("Close").click();
        step(&mut harness, 6);
        let asked = tg_lang::tr::lng_record_lock_cancel_sure();
        assert_eq!(harness.state().0.open_windows().len(), 1, "still open");
        assert!(harness.query_by_label(&asked).is_some());
        harness.get_by_label("Cancel").click();
        step(&mut harness, 6);
        assert_eq!(harness.state().0.open_windows().len(), 1);
        harness.key_press(egui::Key::Escape);
        step(&mut harness, 6);
        assert!(harness.query_by_label(&asked).is_some(), "Escape asks too");
        harness.get_by_label("Discard").click();
        step(&mut harness, 6);
        assert_eq!(
            harness.state().0.open_windows().len(),
            1,
            "only the recording"
        );
        harness.get_by_label("Close").click();
        step(&mut harness, 6);
        assert!(harness.state().0.open_windows().is_empty());
    }

    #[test]
    fn escape_in_a_window_ends_the_answer() {
        let mut harness = own_window(Vec2::new(620.0, 700.0), false, false);
        let chat = session_peers::USER_MIRA.0;
        let view = harness.state_mut().0.field_of(chat).expect("a field");
        view.compose_mut()
            .start_reply(MsgId(1), "Mira".to_owned(), "Hello".to_owned());
        harness.step();
        harness.key_press(egui::Key::Escape);
        for _ in 0..4 {
            harness.step();
        }
        let view = harness.state_mut().0.field_of(chat).expect("a field");
        assert_eq!(view.compose_mut().reply_target().0, None);
    }

    #[test]
    fn the_shortcuts_of_the_field_work_in_a_separate_window() {
        let mut window = window(BIG, false, false);
        let chat = session_peers::USER_SAM;
        let windows = &mut window.state_mut().shell_extras_mut().saved_windows;
        windows.open_window(SavedChatWindow::new(chat, "Sam"));
        steps(&mut window, 6);
        // Without windows of its own the test shows it inside the main one, with the same keys.
        let main = history(&window).active_peer();
        assert_ne!(main, chat);
        // The key would reach the main window too here; with a text it does not record.
        let field = window.state_mut().main_widget_mut().history_mut();
        field.compose_mut().text = "busy".to_owned();
        window.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::R);
        steps(&mut window, 4);
        let windows = &mut window.state_mut().shell_extras_mut().saved_windows;
        let view = windows.field_of(chat.0).expect("a field");
        assert!(view.compose_mut().is_recording());
    }

    #[test]
    fn an_emoji_typed_for_a_sticker_stays_when_no_time_is_chosen() {
        let mut window = window(BIG, false, false);
        go_to(&mut window, Place::Scheduled);
        let field = window.state_mut().main_widget_mut().history_mut();
        field.compose_mut().text = "\u{1f44d}".to_owned();
        steps(&mut window, 20);
        let list = history(&window).last_compose_rect().left_top() + Vec2::new(40.0, -40.0);
        click(&mut window, list);
        let box_open = |w: &Window| history(w).schedule_box().is_some();
        assert!(box_open(&window), "the sticker asks for its time");
        window.get_by_label("Cancel").click();
        steps(&mut window, 6);
        assert!(!box_open(&window));
        let field = window.state_mut().main_widget_mut().history_mut();
        assert_eq!(field.compose_mut().text, "\u{1f44d}");
    }

    #[test]
    fn a_link_with_a_text_leaves_the_text_of_the_other_chat_alone() {
        let mut window = window(BIG, false, false);
        let (here, there) = (session_peers::USER_MIRA, session_peers::USER_SAM);
        window.state_mut().open_peer_history_from_shortcut(here);
        come_to_rest(&mut window);
        let field = window.state_mut().main_widget_mut().history_mut();
        field.compose_mut().text = "for Mira".to_owned();
        steps(&mut window, 4);
        window.state_mut().open_peer_history_from_shortcut(there);
        let main = window.state_mut().main_widget_mut();
        main.prefill_compose(there, "from the link".to_owned());
        steps(&mut window, 6);
        let main = window.state_mut().main_widget_mut();
        assert_eq!(main.history_mut().compose_mut().text, "from the link");
        window.state_mut().open_peer_history_from_shortcut(here);
        steps(&mut window, 6);
        let main = window.state_mut().main_widget_mut();
        assert_eq!(main.history_mut().compose_mut().text, "for Mira");
    }

    #[test]
    fn direct_messages_close_with_the_chat_they_were_opened_from() {
        let mut window = window(BIG, false, false);
        go_to(&mut window, Place::Direct);
        let there = session_peers::USER_MIRA;
        window.state_mut().open_peer_history_from_shortcut(there);
        steps(&mut window, 6);
        assert!(!history(&window).is_monoforum_open());
        assert_eq!(history(&window).field_place(), SendPlace::chat(there));
    }
    /// The panel belongs to the field it was opened for.
    #[test]
    fn the_panel_closes_with_its_place() {
        let mut window = window(BIG, false, false);
        go_to(&mut window, Place::Topic);
        open_panel(&mut window);
        assert!(panel_rect(&window).is_some());
        let widget = window.state_mut().main_widget_mut().history_mut();
        widget.open_section(HistorySectionKind::ForumTopicHistory {
            peer_id: Place::Topic.chat(),
            topic_root_id: FORUM_GENERAL_TOPIC_ID,
        });
        steps(&mut window, 4);
        assert_eq!(panel_rect(&window), None);
    }

    /// A chat in a window of its own.
    fn own_window(size: Vec2, night: bool, wgpu: bool) -> Harness<'static, OwnWindow> {
        let mut windows = SavedWindowsManager::new();
        let mut window = SavedChatWindow::new(session_peers::USER_MIRA, "Mira Vance");
        (window.width, window.height) = (size.x, size.y);
        windows.open_window(window);
        let palette = if night {
            Palette::night()
        } else {
            Palette::day()
        };
        let mut builder = Harness::builder()
            .with_size(size + Vec2::new(20.0, 60.0))
            .with_step_dt(0.05)
            .allow_missing_glyphs()
            .with_accessibility_check(false);
        if wgpu {
            builder = builder.renderer(tg_test_support::serialized_wgpu_renderer());
        }
        let mut harness = builder
            .with_context_setup(move |ctx| {
                tg_ui::fonts::register_tdesktop_fonts(ctx);
                ctx.set_visuals(if night {
                    Palette::night().to_egui_visuals(ThemeMode::Night)
                } else {
                    Palette::day().to_egui_visuals(ThemeMode::Day)
                });
            })
            .build_ui_state(
                move |ui, (windows, session): &mut OwnWindow| {
                    let _ = windows.show_viewports(ui.ctx(), &palette, false, session);
                },
                (windows, MockSession::new(true)),
            );
        for _ in 0..20 {
            harness.step();
        }
        harness
    }

    type OwnWindow = (SavedWindowsManager, MockSession);

    #[test]
    fn a_window_of_a_chat_has_the_panel_too() {
        let mut harness = own_window(Vec2::new(620.0, 700.0), false, false);
        let count = |h: &Harness<'static, OwnWindow>| {
            let chat = session_peers::USER_MIRA;
            HistoryBackend::load_slice_around(&h.state().1, chat, MsgId::SHOW_AT_END, 200, 0)
                .messages
                .len()
        };
        let before = count(&harness);
        harness.get_by_label("Emoji, stickers and GIFs").click();
        for _ in 0..30 {
            harness.step();
        }
        let id = egui::Id::unique("tg_tabbed_panel_area");
        let panel = harness.ctx.memory(|m| m.area_rect(id)).expect("the panel");
        // The tab in the middle, and then the first sticker.
        for pos in [
            panel.center_top() + Vec2::new(0.0, 28.0),
            panel.min + Vec2::new(60.0, 150.0),
        ] {
            harness.hover_at(pos);
            harness.step();
            harness.drag_at(pos);
            harness.step();
            harness.drop_at(pos);
            for _ in 0..20 {
                harness.step();
            }
        }
        assert_eq!(count(&harness), before + 1);
    }

    /// The gear of the panel opens the settings of the sets, which are in the main window.
    #[test]
    fn the_gear_of_the_panel_works_in_a_separate_window() {
        let mut window = window(BIG, false, false);
        let windows = &mut window.state_mut().shell_extras_mut().saved_windows;
        windows.open_window(SavedChatWindow::new(session_peers::USER_SAM, "Sam"));
        steps(&mut window, 6);
        // Without windows of its own the test shows it inside the main one.
        window
            .get_all_by_label("Emoji, stickers and GIFs")
            .last()
            .expect("the button")
            .click();
        steps(&mut window, 30);
        assert!(panel_rect(&window).is_some());
        let gear = tg_lang::tr::lng_stickers_installed_tab();
        window.get_by_label(&gear).click();
        steps(&mut window, 30);
        let session = window.state().session().expect("signed in");
        let shown = session.main_section();
        assert!(
            matches!(
                shown,
                Some(crate::window::section::SectionMemento::Settings { .. })
            ),
            "{shown:?}"
        );
        assert_eq!(panel_rect(&window), None, "the panel closes");
    }

    #[test]
    fn own_window_snapshot() {
        let dir = std::env::var_os("PLACES_SNAP_DIR").map(std::path::PathBuf::from);
        let smallest = Vec2::new(WINDOW_MIN_WIDTH as f32, WINDOW_MIN_HEIGHT as f32);
        for (name, size) in [("1024", BIG), ("smallest", smallest)] {
            for (theme, night) in [("day", false), ("night", true)] {
                let mut harness = own_window(size, night, dir.is_some());
                harness.get_by_label("Emoji, stickers and GIFs").click();
                for _ in 0..30 {
                    harness.step();
                }
                if let Some(dir) = &dir {
                    std::fs::create_dir_all(dir).expect("create snap dir");
                    let picture = harness.render().expect("render");
                    let file = format!("window_{name}_{theme}_panel.png");
                    picture.save(dir.join(file)).expect("save");
                }
            }
        }
    }

    /// Every place in the window, written to `PLACES_SNAP_DIR`; without it only one is painted.
    #[test]
    fn places_in_the_window_snapshot() {
        let dir = std::env::var_os("PLACES_SNAP_DIR").map(std::path::PathBuf::from);
        let smallest = Vec2::new(WINDOW_MIN_WIDTH as f32, WINDOW_MIN_HEIGHT as f32);
        for place in PLACES {
            for (name, size) in [("1024", BIG), ("smallest", smallest)] {
                for (theme, night) in [("day", false), ("night", true)] {
                    let mut window = window(size, night, dir.is_some());
                    go_to(&mut window, place);
                    let field = history(&window).last_compose_rect();
                    let inside = Rect::from_min_size(egui::Pos2::ZERO, size);
                    assert!(
                        field.is_positive() && inside.contains_rect(field),
                        "{place:?} {name}: {field}"
                    );
                    let Some(dir) = &dir else {
                        break;
                    };
                    std::fs::create_dir_all(dir).expect("create snap dir");
                    let file = format!("{place:?}_{name}_{theme}").to_lowercase();
                    let picture = window.render().expect("render");
                    let path = dir.join(format!("{file}.png"));
                    picture.save(path).expect("save");
                    open_panel(&mut window);
                    let picture = window.render().expect("render");
                    let path = dir.join(format!("{file}_panel.png"));
                    picture.save(path).expect("save");
                }
            }
        }
    }
}
