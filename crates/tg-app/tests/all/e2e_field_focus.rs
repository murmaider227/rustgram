//! Who has the keyboard (`MainWidget::setInnerFocus`, `HistoryWidget::setInnerFocus`): each test
//! clicks as a person does, types without a click on the field, and looks where the letters are.

use egui::{Event, ImeEvent, Key, Modifiers, Pos2, Vec2};
use egui_kittest::kittest::Queryable;
use tg_app::dialogs::backend::{DialogListQuery, DialogsBackend};
use tg_app::history::HistoryWidget;
use tg_app::history::compose::ComposeMode;
use tg_app::history::mock_ext::{DEMO_CHANNEL_PEER_ID, DEMO_CHANNEL_POST_ID};
use tg_app::history::sections_ui::HistorySectionKind;
use tg_app::stand_in::mock_session::session_peers;
use tg_app::stand_in::types::{FilterId, MsgId, PeerId};
use tg_app::window::section::SectionShow;

use crate::common::{
    AppTestState, build_harness, click_at, press_key, right_click_at, settle_layout, step_frames,
    type_text,
};

type App = egui_kittest::Harness<'static, AppTestState>;

fn app() -> App {
    let mut app = build_harness(AppTestState::main_workspace(), Vec2::new(1280.0, 800.0));
    settle_layout(&mut app);
    app
}

fn row(app: &App, peer: PeerId) -> Pos2 {
    let controller = &app.state().controller;
    let query = DialogListQuery::Filter(FilterId::ALL);
    let slice = controller.mock_session().dialog_slice(query, 0, 40);
    let index = slice.entries.iter().position(|d| d.peer_id == peer);
    let index = index.expect("in the list");
    let layout = controller.session().expect("session").layout();
    // The search bar is 54 points high, a row 62; the first one is the archive.
    let x = layout.filters_width as f32 + layout.dialogs_width as f32 * 0.5;
    Pos2::new(x, 54.0 + (index as f32 + 1.5) * 62.0)
}

fn open(app: &mut App, peer: PeerId) {
    let at = row(app, peer);
    click_at(app, at);
    step_frames(app, 3);
    assert_eq!(history(app).active_peer(), peer);
}

fn history(app: &mut App) -> &mut HistoryWidget {
    let controller = &mut app.state_mut().controller;
    controller.main_widget_mut().history_mut()
}

fn dialogs(app: &mut App) -> &mut tg_app_info::dialogs::widget::DialogsPanel {
    app.state_mut().controller.main_widget_mut().dialogs_mut()
}

/// The search of the open chat, in the column with the list of chats.
fn chat_search_open(app: &mut App) -> bool {
    dialogs(app).searches_in_chat()
}

fn field(app: &mut App) -> String {
    history(app).compose_mut().text.clone()
}

fn search(app: &mut App) -> String {
    let controller = &mut app.state_mut().controller;
    let list = controller.main_widget_mut().dialogs_mut();
    list.search_query.clone()
}

/// Types `text` and says that it is in the field and nowhere else.
#[track_caller]
fn writes(app: &mut App, text: &str) {
    let before = field(app);
    let searched = search(app);
    type_text(app, text);
    assert_eq!(field(app), format!("{before}{text}"));
    assert_eq!(search(app), searched);
}

fn message(app: &mut App) -> (MsgId, egui::Rect) {
    let list = history(app).list();
    let shown = list.messages().iter().rev().find_map(|m| {
        let rect = list.last_painted_bubble_rect(m.id)?;
        (!m.is_service() && !m.text.is_empty()).then_some((m.id, rect))
    });
    shown.expect("a message on screen")
}

/// A free place among the messages.
fn beside_messages(app: &mut App) -> Pos2 {
    let (_, bubble) = message(app);
    Pos2::new(1260.0, bubble.center().y)
}

fn choose(app: &mut App, item: &str) {
    let (_, bubble) = message(app);
    right_click_at(app, bubble.left_top() + Vec2::new(16.0, 12.0));
    step_frames(app, 12);
    app.get_by_label(item).click();
    step_frames(app, 4);
}

fn search_bar(app: &mut App) -> Pos2 {
    let controller = &mut app.state_mut().controller;
    let list = controller.main_widget_mut().dialogs_mut();
    list.search_field_rect().expect("the search").center()
}

#[test]
fn an_opened_chat_takes_what_is_typed() {
    let mut app = app();
    // The chat that is open when the program starts.
    writes(&mut app, "first");
    for peer in [session_peers::USER_MIRA, session_peers::USER_THEO] {
        open(&mut app, peer);
        writes(&mut app, "a");
        writes(&mut app, "bc");
    }
    // A click on the chat that is open.
    open(&mut app, session_peers::USER_THEO);
    writes(&mut app, "d");
    // Each chat keeps what was typed in it.
    open(&mut app, session_peers::USER_MIRA);
    assert_eq!(field(&mut app), "abc");
    writes(&mut app, "!");
}

#[test]
fn the_first_letter_after_a_key_that_opens_a_chat_is_not_lost() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    writes(&mut app, "x");
    for key in [Key::ArrowUp, Key::ArrowDown] {
        let before = history(&mut app).active_peer();
        // Both in one frame.
        app.input_mut().events.extend([
            Event::ModifiersChanged(Modifiers::ALT),
            Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::ALT,
            },
            Event::ModifiersChanged(Modifiers::NONE),
            Event::Text("z".to_owned()),
        ]);
        app.step();
        assert_ne!(history(&mut app).active_peer(), before);
        assert!(field(&mut app).ends_with('z'), "{:?}", field(&mut app));
        step_frames(&mut app, 2);
        writes(&mut app, "y");
    }
}

#[test]
fn a_chat_found_with_the_keys_takes_the_keyboard_from_the_search() {
    let mut app = app();
    let at = search_bar(&mut app);
    click_at(&mut app, at);
    let kept = field(&mut app);
    type_text(&mut app, "Theo");
    step_frames(&mut app, 3);
    assert_eq!(search(&mut app), "Theo");
    assert_eq!(field(&mut app), kept, "the search keeps its letters");
    press_key(&mut app, Modifiers::NONE, Key::ArrowDown);
    press_key(&mut app, Modifiers::NONE, Key::Enter);
    step_frames(&mut app, 3);
    assert_eq!(history(&mut app).active_peer(), session_peers::USER_THEO);
    writes(&mut app, "hello");
}

/// The search of one chat is open while another one is on screen: a date is one of the first.
#[test]
fn a_date_of_the_searched_chat_opens_that_chat() {
    let mut app = app();
    open(&mut app, session_peers::GROUP_CORE);
    press_key(&mut app, Modifiers::COMMAND, Key::F);
    step_frames(&mut app, 4);
    let session = app.state_mut().controller.session_mut().expect("session");
    session.show_peer_history(
        session_peers::USER_THEO,
        tg_app::window::section::SectionShow::clear_stack(),
        MsgId::SHOW_AT_UNREAD,
    );
    step_frames(&mut app, 4);
    assert_eq!(history(&mut app).active_peer(), session_peers::USER_THEO);
    app.get_by_label(&tg_lang::tr::lng_sr_search_date()).click();
    step_frames(&mut app, 4);
    assert_eq!(history(&mut app).active_peer(), session_peers::GROUP_CORE);
    let calendar = history(&mut app).calendar_chat();
    assert_eq!(calendar, Some(session_peers::GROUP_CORE));
}

/// Ctrl+F in the open chat, a word, and back out of it.
#[test]
fn escape_leaves_the_search_in_a_chat_in_two_steps() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    writes(&mut app, "draft");
    press_key(&mut app, Modifiers::COMMAND, Key::F);
    step_frames(&mut app, 4);
    type_text(&mut app, "tea");
    step_frames(&mut app, 3);
    assert_eq!(search(&mut app), "tea");
    press_key(&mut app, Modifiers::NONE, Key::Escape);
    step_frames(&mut app, 3);
    assert_eq!(search(&mut app), "");
    assert!(chat_search_open(&mut app), "only the word is gone");
    // The search keeps the keyboard.
    type_text(&mut app, "cup");
    step_frames(&mut app, 3);
    assert_eq!(search(&mut app), "cup");
    for _ in 0..2 {
        press_key(&mut app, Modifiers::NONE, Key::Escape);
        step_frames(&mut app, 3);
    }
    assert!(!chat_search_open(&mut app));
    assert_eq!(history(&mut app).active_peer(), session_peers::USER_THEO);
    assert_eq!(field(&mut app), "draft");
}

#[test]
fn what_is_typed_in_the_search_is_not_torn_away() {
    let mut app = app();
    let at = search_bar(&mut app);
    click_at(&mut app, at);
    type_text(&mut app, "ab");
    step_frames(&mut app, 2);
    // A notification opens a chat, and a message comes, while one types.
    let controller = &mut app.state_mut().controller;
    controller.open_chat_from_notification(
        session_peers::USER_SAM,
        MsgId(0),
        MsgId::SHOW_AT_UNREAD,
        None,
        None,
    );
    type_text(&mut app, "c");
    step_frames(&mut app, 4);
    type_text(&mut app, "d");
    assert_eq!(search(&mut app), "abcd");
    assert_eq!(history(&mut app).active_peer(), session_peers::USER_SAM);
    assert_eq!(field(&mut app), "");
    // The arrows and Up are for the search too, not for the last message of the chat.
    press_key(&mut app, Modifiers::NONE, Key::ArrowUp);
    step_frames(&mut app, 2);
    assert_eq!(history(&mut app).compose_mut().mode, ComposeMode::Normal);
}

#[test]
fn answers_and_edits_begin_and_end_in_the_field() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    choose(&mut app, "Reply");
    let mode = history(&mut app).compose_mut().mode.clone();
    assert!(matches!(mode, ComposeMode::Reply { .. }), "{mode:?}");
    // Escape ends the answer, and the chat stays.
    press_key(&mut app, Modifiers::NONE, Key::Escape);
    step_frames(&mut app, 2);
    assert_eq!(history(&mut app).compose_mut().mode, ComposeMode::Normal);
    writes(&mut app, "after");
    history(&mut app).compose_mut().text.clear();
    step_frames(&mut app, 2);

    // Ctrl+Up answers, Up in the empty field edits; the letters go into both.
    press_key(&mut app, Modifiers::COMMAND, Key::ArrowUp);
    step_frames(&mut app, 2);
    let mode = history(&mut app).compose_mut().mode.clone();
    assert!(matches!(mode, ComposeMode::Reply { .. }), "{mode:?}");
    writes(&mut app, "answer");
    press_key(&mut app, Modifiers::NONE, Key::Enter);
    step_frames(&mut app, 4);
    assert_eq!(field(&mut app), "");
    press_key(&mut app, Modifiers::NONE, Key::ArrowUp);
    step_frames(&mut app, 3);
    let mode = history(&mut app).compose_mut().mode.clone();
    assert!(matches!(mode, ComposeMode::Edit { .. }), "{mode:?}");
    assert_eq!(field(&mut app), "answer");
    writes(&mut app, "ed");
}

#[test]
fn a_click_beside_the_messages_and_a_menu_leave_the_keyboard_to_the_field() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    let at = beside_messages(&mut app);
    click_at(&mut app, at);
    writes(&mut app, "1");
    // A menu has the keys while it is open.
    let (_, bubble) = message(&mut app);
    right_click_at(&mut app, bubble.left_top() + Vec2::new(16.0, 12.0));
    step_frames(&mut app, 4);
    type_text(&mut app, "no");
    assert_eq!(field(&mut app), "1");
    press_key(&mut app, Modifiers::NONE, Key::Escape);
    step_frames(&mut app, 3);
    assert_eq!(history(&mut app).active_peer(), session_peers::USER_THEO);
    writes(&mut app, "2");
}

#[test]
fn the_keys_are_for_selected_messages_until_something_is_typed() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    choose(&mut app, "Select");
    assert_eq!(history(&mut app).list().selected_count(), 1);
    app.input_mut().events.push(Event::Copy);
    app.step();
    let copied =
        app.output().platform_output.commands.iter().any(
            |command| matches!(command, egui::OutputCommand::CopyText(text) if !text.is_empty()),
        );
    assert!(copied, "Ctrl+C copies the message");
    // The first letter is there, and the message stays selected.
    writes(&mut app, "w");
    assert_eq!(history(&mut app).list().selected_count(), 1);

    // Escape ends the selection first, and only it.
    press_key(&mut app, Modifiers::NONE, Key::Escape);
    step_frames(&mut app, 2);
    assert_eq!(history(&mut app).list().selected_count(), 0);
    assert_eq!(history(&mut app).active_peer(), session_peers::USER_THEO);
    writes(&mut app, "x");

    // Delete asks about the message; the box has the keys, and gives them back.
    choose(&mut app, "Select");
    press_key(&mut app, Modifiers::NONE, Key::Delete);
    step_frames(&mut app, 3);
    assert!(app.query_all_by_label("Cancel").count() > 0, "the box asks");
    type_text(&mut app, "q");
    assert_eq!(field(&mut app), "wx");
}

#[test]
fn an_input_method_writes_its_first_letters_over_a_selection() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    choose(&mut app, "Select");
    step_frames(&mut app, 2);
    let ime = app.output().platform_output.ime;
    assert!(ime.is_some(), "the input method is on with nothing focused");
    let preedit = ImeEvent::Preedit {
        text: "に".to_owned(),
        active_range_chars: None,
    };
    app.input_mut().events.push(Event::Ime(preedit));
    app.step();
    let commit = ImeEvent::Commit("日".to_owned());
    app.input_mut().events.push(Event::Ime(commit));
    app.step();
    assert_eq!(field(&mut app), "日");
}

#[test]
fn the_search_in_the_chat_has_the_keyboard_until_it_closes() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    writes(&mut app, "a");
    press_key(&mut app, Modifiers::COMMAND, Key::F);
    step_frames(&mut app, 3);
    assert!(chat_search_open(&mut app));
    type_text(&mut app, "zz");
    // A click among the messages leaves the search its keyboard.
    let at = beside_messages(&mut app);
    click_at(&mut app, at);
    step_frames(&mut app, 2);
    type_text(&mut app, "y");
    assert_eq!(field(&mut app), "a");
    assert_eq!(dialogs(&mut app).search_query, "zzy");
    // The words go first (`Widget::cancelSearch`).
    press_key(&mut app, Modifiers::NONE, Key::Escape);
    step_frames(&mut app, 2);
    assert!(chat_search_open(&mut app) && search(&mut app).is_empty());
    press_key(&mut app, Modifiers::NONE, Key::Escape);
    step_frames(&mut app, 2);
    assert!(!chat_search_open(&mut app));
    assert_eq!(history(&mut app).active_peer(), session_peers::USER_THEO);
    writes(&mut app, "b");
}

#[test]
fn a_box_keeps_the_letters_and_gives_the_keyboard_back() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    writes(&mut app, "a");
    // A box without a field of its own.
    app.state_mut().controller.open_proxy_settings();
    step_frames(&mut app, 6);
    type_text(&mut app, "mi");
    assert_eq!(field(&mut app), "a");
    press_key(&mut app, Modifiers::NONE, Key::Escape);
    step_frames(&mut app, 20);
    assert!(!app.state().controller.layer_stack().is_layer_shown());
    writes(&mut app, "b");
}

#[test]
fn a_window_that_is_not_active_takes_no_keyboard() {
    let mut app = app();
    app.input_mut().events.push(Event::WindowFocused(false));
    app.input_mut().focused = false;
    app.step();
    let controller = &mut app.state_mut().controller;
    controller.open_chat_from_notification(
        session_peers::USER_SAM,
        MsgId(0),
        MsgId::SHOW_AT_UNREAD,
        None,
        None,
    );
    step_frames(&mut app, 4);
    assert_eq!(app.ctx.memory(|m| m.focused()), None);
    app.input_mut().focused = true;
    app.input_mut().events.push(Event::WindowFocused(true));
    app.step();
    writes(&mut app, "back");
}

#[test]
fn page_keys_scroll_while_the_field_has_the_keyboard() {
    let mut app = app();
    press_key(&mut app, Modifiers::NONE, Key::PageDown);
    step_frames(&mut app, 30);
    writes(&mut app, "text");
    let at = |app: &mut App| history(app).list().last_scroll_metrics().offset;
    let before = at(&mut app);
    press_key(&mut app, Modifiers::NONE, Key::PageUp);
    step_frames(&mut app, 3);
    let up = at(&mut app);
    assert!(up + 100.0 < before, "{before} -> {up}");
    press_key(&mut app, Modifiers::NONE, Key::PageDown);
    step_frames(&mut app, 3);
    assert!(up < at(&mut app));
    writes(&mut app, "!");
}

#[test]
fn a_place_of_a_chat_has_its_own_field_with_the_keyboard() {
    let mut app = app();
    assert_eq!(history(&mut app).active_peer(), session_peers::GROUP_CORE);
    writes(&mut app, "chat");
    for section in [
        HistorySectionKind::Scheduled {
            peer_id: session_peers::GROUP_CORE,
            topic_root_id: None,
        },
        HistorySectionKind::ForumTopicHistory {
            peer_id: session_peers::GROUP_CORE,
            topic_root_id: MsgId(1),
        },
    ] {
        history(&mut app).open_section(section);
        step_frames(&mut app, 3);
        assert!(history(&mut app).is_field_shown(), "{section:?}");
        assert_eq!(field(&mut app), "");
        writes(&mut app, "place");
        history(&mut app).close_section();
        step_frames(&mut app, 3);
        assert_eq!(field(&mut app), "chat");
        writes(&mut app, "!");
        history(&mut app).compose_mut().text = "chat".to_owned();
        step_frames(&mut app, 1);
    }
}

#[test]
fn a_chat_opened_in_a_window_behind_another_one_stays_unread() {
    let mut app = app();
    app.input_mut().focused = false;
    app.step();
    let unread = |app: &App| {
        let query = DialogListQuery::Filter(FilterId::ALL);
        let session = app.state().controller.mock_session();
        let entries = session.dialog_slice(query, 0, 40).entries;
        let mut entries = entries.into_iter();
        let mira = entries.find(|d| d.peer_id == session_peers::USER_MIRA);
        mira.expect("in the list").badges.unread_counter
    };
    assert!(unread(&app) > 0);
    // From a key or a link, while the window is behind another one.
    let session = app.state_mut().controller.session_mut();
    session.expect("session").show_peer_history(
        session_peers::USER_MIRA,
        SectionShow::clear_stack(),
        MsgId::SHOW_AT_UNREAD,
    );
    let before = unread(&app);
    step_frames(&mut app, 10);
    assert_eq!(history(&mut app).active_peer(), session_peers::USER_MIRA);
    assert_eq!(unread(&app), before);
}

#[test]
fn nothing_is_typed_where_there_is_no_field_or_while_something_is_recorded() {
    let mut app = app();
    // One cannot write to this channel.
    open(&mut app, session_peers::CHANNEL_DEV_LOG);
    assert!(!history(&mut app).is_field_shown());
    type_text(&mut app, "lost");
    assert_eq!(app.ctx.memory(|m| m.focused()), None);
    assert_eq!(search(&mut app), "");

    open(&mut app, session_peers::USER_THEO);
    assert_eq!(field(&mut app), "");
    press_key(&mut app, Modifiers::COMMAND, Key::R);
    step_frames(&mut app, 3);
    assert!(history(&mut app).compose_mut().is_recording());
    type_text(&mut app, "no");
    assert_eq!(field(&mut app), "");
    let _ = history(&mut app).compose_mut().stop_recording();
    step_frames(&mut app, 3);
    writes(&mut app, "yes");
}

#[test]
fn a_chosen_emoji_and_a_sent_text_leave_the_keyboard_to_the_field() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    history(&mut app).insert_emoji_from_panel("🙂", 0);
    step_frames(&mut app, 2);
    writes(&mut app, " ok");
    app.get_by_label("Send").click();
    step_frames(&mut app, 4);
    assert_eq!(field(&mut app), "");
    writes(&mut app, "next");
}

#[test]
fn a_side_panel_and_an_attached_file_give_the_keyboard_back() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    for _ in 0..2 {
        // It opens, and it closes.
        press_key(&mut app, Modifiers::COMMAND, Key::Backslash);
        step_frames(&mut app, 10);
        writes(&mut app, "p");
    }
    history(&mut app).open_attach_box(false);
    step_frames(&mut app, 6);
    type_text(&mut app, "caption");
    assert_eq!(field(&mut app), "pp");
    history(&mut app).close_attach_box();
    step_frames(&mut app, 3);
    writes(&mut app, "!");
}

#[test]
fn comments_and_the_media_viewer_give_the_keyboard_to_the_field() {
    let mut app = app();
    open(&mut app, DEMO_CHANNEL_PEER_ID);
    history(&mut app).open_section(HistorySectionKind::Replies {
        peer_id: DEMO_CHANNEL_PEER_ID,
        root_msg_id: DEMO_CHANNEL_POST_ID,
    });
    step_frames(&mut app, 4);
    writes(&mut app, "comment");

    let mut app = self::app();
    writes(&mut app, "a");
    let controller = &mut app.state_mut().controller;
    controller.open_history_media(session_peers::GROUP_CORE, MsgId(102), None);
    step_frames(&mut app, 6);
    assert!(app.state().controller.media_overlay().is_open());
    type_text(&mut app, "x");
    assert_eq!(field(&mut app), "a");
    press_key(&mut app, Modifiers::NONE, Key::Escape);
    step_frames(&mut app, 30);
    assert!(!app.state().controller.media_overlay().is_open());
    writes(&mut app, "b");
}

#[test]
fn the_switcher_of_chats_gives_the_keyboard_to_the_chat_it_opens() {
    let mut app = app();
    let before = history(&mut app).active_peer();
    writes(&mut app, "a");
    let ctrl = Modifiers::COMMAND;
    let tab = |pressed| Event::Key {
        key: Key::Tab,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: ctrl,
    };
    // Ctrl goes down, Tab is pressed, Ctrl is let go.
    for event in [Event::ModifiersChanged(ctrl), tab(true), tab(false)] {
        app.input_mut().events.push(event);
        app.step();
    }
    app.input_mut()
        .events
        .push(Event::ModifiersChanged(Modifiers::NONE));
    step_frames(&mut app, 6);
    assert_ne!(history(&mut app).active_peer(), before);
    writes(&mut app, "b");

    // Enter in the switcher chooses, and sends nothing of what is in the field.
    let before = history(&mut app).active_peer();
    for event in [Event::ModifiersChanged(ctrl), tab(true)] {
        app.input_mut().events.push(event);
        app.step();
    }
    let enter = Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    app.input_mut().events.push(enter);
    app.step();
    let let_go = Event::ModifiersChanged(Modifiers::NONE);
    app.input_mut().events.push(let_go);
    step_frames(&mut app, 6);
    assert_ne!(history(&mut app).active_peer(), before);
    open(&mut app, before);
    assert_eq!(field(&mut app), "b", "the draft is still there");
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// Everything in one frame, as it comes from a person who types faster than the program draws.
fn in_one_frame(app: &mut App, events: impl IntoIterator<Item = Event>) {
    app.input_mut().events.extend(events);
    app.step();
}

fn letters(text: &str) -> Event {
    Event::Text(text.to_owned())
}

fn own_texts(app: &mut App) -> Vec<String> {
    let messages = history(app).list().messages();
    messages.iter().map(|m| m.text.text.clone()).collect()
}

#[test]
fn enter_in_the_search_sends_nothing_from_the_chat() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    writes(&mut app, "draft");
    let sent = own_texts(&mut app).len();
    let at = search_bar(&mut app);
    for searched in ["", "zzzz"] {
        click_at(&mut app, at);
        type_text(&mut app, searched);
        press_key(&mut app, Modifiers::NONE, Key::Enter);
        step_frames(&mut app, 4);
        assert_eq!(own_texts(&mut app).len(), sent, "{searched:?}");
        assert_eq!(field(&mut app), "draft", "{searched:?}");
    }
}

#[test]
fn letters_and_enter_of_one_frame_keep_their_order() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    let enter = || key(Key::Enter, Modifiers::NONE);
    in_one_frame(&mut app, [letters("one"), enter(), letters("t")]);
    step_frames(&mut app, 3);
    type_text(&mut app, "wo");
    assert_eq!(own_texts(&mut app).last().map(String::as_str), Some("one"));
    assert_eq!(field(&mut app), "two");
}

#[test]
fn letters_before_the_key_that_opens_a_chat_stay_in_theirs() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    let next = key(Key::ArrowDown, Modifiers::ALT);
    in_one_frame(&mut app, [letters("old"), next, letters("n")]);
    step_frames(&mut app, 3);
    type_text(&mut app, "ew");
    assert_ne!(history(&mut app).active_peer(), session_peers::USER_THEO);
    assert!(field(&mut app).ends_with("new"), "{:?}", field(&mut app));
    assert!(!field(&mut app).contains("old"), "{:?}", field(&mut app));
    open(&mut app, session_peers::USER_THEO);
    assert_eq!(field(&mut app), "old");
}

#[test]
fn letters_typed_while_a_mouse_button_is_down_are_not_lost() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    writes(&mut app, "a");
    let pos = beside_messages(&mut app);
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    in_one_frame(&mut app, [Event::PointerMoved(pos)]);
    in_one_frame(&mut app, [button(true)]);
    step_frames(&mut app, 2);
    writes(&mut app, "b");
    writes(&mut app, "c");
    in_one_frame(&mut app, [button(false)]);
    step_frames(&mut app, 2);
    writes(&mut app, "d");
}

#[test]
fn enter_takes_the_chosen_emoji_and_sends_nothing() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    let sent = own_texts(&mut app).len();
    type_text(&mut app, ":smile");
    step_frames(&mut app, 4);
    press_key(&mut app, Modifiers::NONE, Key::Enter);
    step_frames(&mut app, 4);
    assert_eq!(
        own_texts(&mut app).len(),
        sent,
        "{:?}",
        own_texts(&mut app).last()
    );
    let text = field(&mut app);
    assert!(
        !text.is_empty() && !text.contains("smile") && !text.contains('\n'),
        "{text:?}"
    );
}

#[test]
fn tab_chooses_a_suggestion_and_leaves_the_keyboard_in_the_field() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    type_text(&mut app, ":smile");
    step_frames(&mut app, 4);
    press_key(&mut app, Modifiers::NONE, Key::Tab);
    step_frames(&mut app, 3);
    let text = field(&mut app);
    assert!(!text.is_empty() && !text.contains("smile"), "{text:?}");
    writes(&mut app, "x");
}

#[test]
fn keys_in_the_search_choose_nothing_in_the_lists_over_the_field() {
    for typed in ["@", "#", ":smile"] {
        let mut app = app();
        type_text(&mut app, typed);
        step_frames(&mut app, 4);
        let at = search_bar(&mut app);
        click_at(&mut app, at);
        step_frames(&mut app, 2);
        type_text(&mut app, "zz");
        press_key(&mut app, Modifiers::NONE, Key::Enter);
        step_frames(&mut app, 2);
        type_text(&mut app, "y");
        assert_eq!(field(&mut app), typed);
        assert_eq!(search(&mut app), "zzy", "{typed}");
    }
}

#[test]
fn escape_in_the_search_closes_nothing_in_the_chat() {
    let mut app = app();
    type_text(&mut app, ":smile");
    step_frames(&mut app, 4);
    let at = search_bar(&mut app);
    click_at(&mut app, at);
    type_text(&mut app, "zz");
    let chat = history(&mut app).active_peer();
    press_key(&mut app, Modifiers::NONE, Key::Escape);
    step_frames(&mut app, 3);
    assert_eq!(search(&mut app), "");
    assert_eq!(history(&mut app).active_peer(), chat);
    // The suggestions are still there: Enter chooses in them.
    let at = history(&mut app).last_compose_rect().center();
    click_at(&mut app, at);
    press_key(&mut app, Modifiers::NONE, Key::Enter);
    step_frames(&mut app, 3);
    let text = field(&mut app);
    assert!(!text.is_empty() && !text.contains("smile"), "{text:?}");
}

#[test]
fn undo_does_not_bring_back_what_was_sent_or_belongs_elsewhere() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    for letter in ["s", "e", "c", "r", "e", "t"] {
        writes(&mut app, letter);
        step_frames(&mut app, 20);
    }
    press_key(&mut app, Modifiers::NONE, Key::Enter);
    step_frames(&mut app, 40);
    assert_eq!(field(&mut app), "");
    let undo = |app: &mut App| {
        press_key(app, Modifiers::COMMAND, Key::Z);
        step_frames(app, 2);
        field(app)
    };
    assert_eq!(undo(&mut app), "", "the sent text");
    // The text of an edit is not for a new message.
    press_key(&mut app, Modifiers::NONE, Key::ArrowUp);
    step_frames(&mut app, 40);
    assert_eq!(field(&mut app), "secret");
    press_key(&mut app, Modifiers::NONE, Key::Escape);
    step_frames(&mut app, 40);
    assert_eq!(field(&mut app), "");
    assert_eq!(undo(&mut app), "", "the text of the edit");
    // Undo in the field still works.
    writes(&mut app, "a");
    step_frames(&mut app, 60);
    writes(&mut app, "b");
    step_frames(&mut app, 60);
    assert_ne!(undo(&mut app), "ab");
}

#[test]
fn what_an_input_method_has_not_finished_is_no_draft() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    writes(&mut app, "a");
    let preedit = Event::Ime(ImeEvent::Preedit {
        text: "ni".to_owned(),
        active_range_chars: None,
    });
    in_one_frame(&mut app, [preedit]);
    step_frames(&mut app, 200);
    let place = history(&mut app).field_place();
    let session = &app.state().controller.session_handle();
    let draft = tg_app::history::backend::HistoryBackend::load_place_draft(session, place);
    assert_eq!(draft.map(|d| d.text.text), Some("a".to_owned()));
    in_one_frame(&mut app, [Event::Ime(ImeEvent::Commit("你".to_owned()))]);
    assert_eq!(field(&mut app), "a你");
}

#[test]
fn an_input_method_that_ends_after_the_chat_was_changed_writes_nothing_twice() {
    let preedit = |text: &str| {
        Event::Ime(ImeEvent::Preedit {
            text: text.to_owned(),
            active_range_chars: None,
        })
    };
    let commit = |text: &str| Event::Ime(ImeEvent::Commit(text.to_owned()));
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    writes(&mut app, "a");
    in_one_frame(&mut app, [preedit("ni")]);
    in_one_frame(&mut app, [key(Key::ArrowDown, Modifiers::ALT)]);
    let next = history(&mut app).active_peer();
    assert_ne!(next, session_peers::USER_THEO);
    let before = field(&mut app);
    // What was not finished is committed late, into the field that is there now.
    in_one_frame(&mut app, [commit("ni")]);
    step_frames(&mut app, 2);
    assert_eq!(field(&mut app), before);
    // What is written here is written.
    in_one_frame(&mut app, [preedit("ni")]);
    in_one_frame(&mut app, [commit("ni")]);
    assert_eq!(field(&mut app), format!("{before}ni"));
    open(&mut app, session_peers::USER_THEO);
    assert_eq!(field(&mut app), "ani");
}

#[test]
fn the_box_for_a_link_has_the_letters() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    writes(&mut app, "word");
    press_key(&mut app, Modifiers::COMMAND, Key::A);
    press_key(&mut app, Modifiers::COMMAND, Key::K);
    step_frames(&mut app, 3);
    type_text(&mut app, "x");
    assert_eq!(field(&mut app), "word");
}

#[test]
fn an_edit_that_comes_back_does_not_take_the_keyboard_from_the_search() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    let (id, _) = message(&mut app);
    let at = search_bar(&mut app);
    click_at(&mut app, at);
    type_text(&mut app, "a");
    // The stored edits are read a moment after the start.
    let edit = tg_app::history::backend::EditDraft {
        msg_id: id,
        text: tg_text::TextWithEntities::simple("half"),
    };
    let place = history(&mut app).field_place();
    let session = &mut app.state().controller.session_handle();
    tg_app::history::backend::HistoryBackend::save_place_edit(session, place, Some(edit));
    step_frames(&mut app, 40);
    assert_eq!(field(&mut app), "half");
    type_text(&mut app, "b");
    assert_eq!(search(&mut app), "ab");
}

#[test]
fn page_keys_of_the_chat_list_leave_the_messages_where_they_are() {
    let mut app = app();
    press_key(&mut app, Modifiers::NONE, Key::PageDown);
    step_frames(&mut app, 10);
    press_key(&mut app, Modifiers::COMMAND, Key::F);
    step_frames(&mut app, 3);
    let at = search_bar(&mut app);
    click_at(&mut app, at);
    type_text(&mut app, "a");
    step_frames(&mut app, 3);
    let offset = |app: &mut App| history(app).list().last_scroll_metrics().offset;
    let before = offset(&mut app);
    press_key(&mut app, Modifiers::NONE, Key::PageUp);
    step_frames(&mut app, 3);
    assert!((offset(&mut app) - before).abs() < 1.0);
}

#[test]
fn a_menu_of_the_chat_list_has_the_keys_while_no_chat_is_open() {
    let mut app = app();
    let at = row(&app, session_peers::USER_MIRA);
    let session = app.state_mut().controller.session_mut();
    session
        .expect("session")
        .clear_section_stack(SectionShow::clear_stack());
    step_frames(&mut app, 3);
    press_key(&mut app, Modifiers::NONE, Key::ArrowDown);
    right_click_at(&mut app, at);
    step_frames(&mut app, 4);
    press_key(&mut app, Modifiers::NONE, Key::ArrowDown);
    press_key(&mut app, Modifiers::NONE, Key::Enter);
    step_frames(&mut app, 3);
    let active = app.state_mut().controller.session_mut();
    assert_eq!(active.expect("session").active_peer(), PeerId::ZERO);
}

#[test]
fn letters_with_no_chat_open_go_to_the_search() {
    let mut app = app();
    let session = app.state_mut().controller.session_mut();
    session
        .expect("session")
        .clear_section_stack(SectionShow::clear_stack());
    step_frames(&mut app, 3);
    in_one_frame(&mut app, [letters("t")]);
    type_text(&mut app, "heo");
    assert_eq!(search(&mut app), "theo");
}

#[test]
fn buttons_can_be_reached_and_pressed_with_the_keyboard() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    writes(&mut app, "a");
    let focused = |app: &App| app.ctx.memory(|m| m.focused());
    let field_id = focused(&app);
    let mut reached = std::collections::HashSet::new();
    for _ in 0..12 {
        press_key(&mut app, Modifiers::NONE, Key::Tab);
        step_frames(&mut app, 3);
        reached.insert(focused(&app));
    }
    assert!(reached.len() > 6, "{reached:?}");
    // Shift+Tab goes back over them, and a space presses a button and is not written.
    app.get_by_label("Emoji, stickers and GIFs").focus();
    step_frames(&mut app, 3);
    assert_ne!(focused(&app), field_id);
    press_key(&mut app, Modifiers::NONE, Key::Space);
    step_frames(&mut app, 3);
    assert_eq!(field(&mut app), "a");
    let main = app.state_mut().controller.main_widget_mut();
    assert!(main.tabbed_panel_mut().is_open());
}

#[test]
fn enter_with_a_modifier_is_not_for_the_suggestions() {
    let mut app = app();
    open(&mut app, session_peers::USER_THEO);
    type_text(&mut app, ":smile");
    step_frames(&mut app, 4);
    press_key(&mut app, Modifiers::SHIFT, Key::Enter);
    step_frames(&mut app, 2);
    assert_eq!(field(&mut app), ":smile\n");
}
