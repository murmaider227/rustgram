//! One press of Escape is one step (`Window::LayerStackWidget`, `Ui::PopupMenu`,
//! `HistoryWidget::escape`): everything that can lie over the window is opened over a chat with the
//! profile at its side, and closed again step by step. While it is there, no key reaches the chat.

use egui::{Context, Event, Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, HarnessBuilder};
use tg_app::bots::AppBotsHost;
use tg_app::boxes::BoxKind;
use tg_app::boxes::compose_ai::{ComposeAiBoxState, CreateAiToneBoxState, TranslateBoxState};
use tg_app::boxes::confirm::{ConfirmBoxState, ConfirmTag};
use tg_app::boxes::self_destruct::{SelfDestructionBoxState, SelfDestructionBoxType};
use tg_app::business::AppBusinessHost;
use tg_app::export::AppExportHost;
use tg_app::history::HistoryWidget;
use tg_app::history::backend::HistoryMedia;
use tg_app::history::compose_boxes::{CreatePollBoxState, ScheduleBoxMode, ScheduleBoxState};
use tg_app::live::host::LiveActiveWorkspace;
use tg_app::payments::{AppPaymentsHost, PaymentsScreen};
use tg_app::settings::SettingsSection;
use tg_app::stand_in::mock_session::session_peers;
use tg_app::stand_in::types::{MsgId, PeerId};
use tg_app::statistics::AppStatisticsHost;
use tg_app::stories::AppStoriesHost;
use tg_app::themes::AppThemesHost;
use tg_app::wallet::AppWalletHost;
use tg_app::window::controller::WindowController;
use tg_app::window::section::{SectionShow, SettingsPage};
use tg_text::TextWithEntities;
use tg_tl::{Identifiable, functions as tl_fns};

use crate::common::{AppTestState, click_at, init_headless_env, right_click_at};

const CHAT: PeerId = session_peers::USER_MIRA;
const NOW: i32 = 1_795_341_600;

/// The window with the pages that other crates draw over it, as `TgforkApp` puts them together.
struct Shell {
    app: AppTestState,
    stories: AppStoriesHost,
    calls: tg_app::calls::AppCallsHost,
}

impl Shell {
    fn show(&mut self, ui: &mut egui::Ui) {
        self.app.show(ui);
        let ctx = &ui.ctx().clone();
        let controller = &mut self.app.controller;
        let (palette, mode) = (&controller.palette(), controller.theme_mode());
        controller.dispatch_demo_overlay_requests(ctx);
        AppStatisticsHost::update_and_render(ctx, palette, mode);
        AppExportHost::update_and_render(ctx, palette, mode);
        AppPaymentsHost::update_and_render(ctx, palette, mode);
        AppWalletHost::update_and_render(ctx, palette, mode);
        AppBusinessHost::update_and_render(ctx, palette, mode);
        AppBotsHost::update_and_render(ctx, palette, mode);
        AppThemesHost::update_and_render(ctx, palette.layer_backdrop, palette.divider);
        self.stories.update_and_render(ctx, palette);
        self.calls.update_and_render(ui);
    }
}

type App = Harness<'static, Shell>;

fn window(app: &mut App) -> &mut WindowController {
    &mut app.state_mut().app.controller
}

fn history(app: &mut App) -> &mut HistoryWidget {
    window(app).main_widget_mut().history_mut()
}

fn frames(app: &mut App, count: usize) {
    for _ in 0..count {
        app.step();
    }
}

fn open_chat(app: &mut App) {
    let session = window(app).session_mut().expect("session");
    session.show_peer_history(CHAT, SectionShow::clear_stack(), MsgId::SHOW_AT_END);
    session.toggle_peer_info(CHAT);
}

/// The chat is open, with its profile at the side.
fn app() -> App {
    init_headless_env();
    let shell = Shell {
        app: AppTestState::main_workspace(),
        stories: AppStoriesHost::new(),
        calls: tg_app::calls::AppCallsHost::new(),
    };
    let mut app = HarnessBuilder::default()
        .with_size(Vec2::new(1360.0, 820.0))
        .with_step_dt(0.05)
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .with_context_setup(tg_ui::fonts::register_tdesktop_fonts)
        .build_ui_state(|ui, shell: &mut Shell| shell.show(ui), shell);
    frames(&mut app, 3);
    open_chat(&mut app);
    frames(&mut app, 20);
    assert!(in_chat(&mut app) && has_side(&mut app));
    app
}

fn in_chat(app: &mut App) -> bool {
    let session = window(app).session().expect("session");
    session.active_peer() == CHAT && session.main_section().is_none()
}

fn has_side(app: &mut App) -> bool {
    let session = window(app).session().expect("session");
    session.third_section().is_some()
}

fn press(app: &mut App, modifiers: Modifiers, key: Key) {
    app.key_press_modifiers(modifiers, key);
    frames(app, 12);
}

fn escape(app: &mut App) {
    press(app, Modifiers::NONE, Key::Escape);
}

fn write(app: &mut App, text: &str) {
    app.input_mut().events.push(Event::Text(text.to_owned()));
    frames(app, 2);
}

fn field(app: &mut App) -> String {
    history(app).compose_mut().text.clone()
}

fn is_over(app: &App) -> bool {
    tg_ui::over::is_covered(&app.ctx) || tg_ui::over::has_keys(&app.ctx)
}

/// Nothing that is pressed now comes to the chat, and it is not read.
#[track_caller]
fn chat_is_deaf(app: &mut App, name: &str) {
    let before = field(app);
    let place = history(app).field_place();
    write(app, "zz");
    let held = |key| (Modifiers::COMMAND, key);
    for (modifiers, key) in [
        held(Key::F),
        held(Key::Num2),
        (Modifiers::ALT, Key::ArrowDown),
        (Modifiers::NONE, Key::PageUp),
        (Modifiers::NONE, Key::Delete),
    ] {
        app.key_press_modifiers(modifiers, key);
        frames(app, 2);
    }
    assert_eq!(field(app), before, "{name}: typed into the chat");
    let chat = window(app).session().expect("session").active_peer();
    assert_eq!(chat, CHAT, "{name}: another chat");
    assert_eq!(history(app).field_place(), place, "{name}");
    assert!(
        !history(app).is_chat_search_open(),
        "{name}: the search of the chat"
    );
    if tg_ui::over::is_covered(&app.ctx) {
        assert!(
            !history(app).inner().is_marking_as_read(),
            "{name}: the chat is read under it"
        );
    }
}

/// Opens something, and counts the presses until it is gone and until the chat is closed.
#[track_caller]
fn check(name: &str, steps: usize, open: impl FnOnce(&mut App)) {
    let mut app = app();
    write(&mut app, "a");
    assert_eq!(field(&mut app), "a", "{name}: the field has the keyboard");
    open(&mut app);
    frames(&mut app, 6);
    assert!(is_over(&app), "{name}: not open");
    chat_is_deaf(&mut app, name);
    for step in 1..=steps {
        assert!(is_over(&app), "{name}: gone after {} steps", step - 1);
        escape(&mut app);
        let chat = window(&mut app).session().expect("session").active_peer();
        assert_eq!(chat, CHAT, "{name}: step {step} closed the chat");
    }
    assert!(in_chat(&mut app), "{name}: the chat is there again");
    assert!(!is_over(&app), "{name}: still there after {steps} steps");
    assert!(has_side(&mut app), "{name}: the profile at the side");
    // The keyboard is back where it was.
    write(&mut app, "b");
    assert_eq!(field(&mut app), "ab", "{name}: the keyboard");
    escape(&mut app);
    assert!(!in_chat(&mut app), "{name}: now the chat");
}

fn ctx(app: &App) -> Context {
    app.ctx.clone()
}

fn click(app: &mut App, label: &str) {
    app.get_by_label(label).click();
    frames(app, 4);
}

#[test]
fn pages_of_other_crates() {
    check("stars", 1, |app| {
        AppPaymentsHost::open_screen(&ctx(app), PaymentsScreen::Stars);
    });
    check("gifts", 1, |app| {
        AppPaymentsHost::open_screen(&ctx(app), PaymentsScreen::StarGifts);
    });
    check("premium", 1, |app| {
        AppPaymentsHost::open_screen(&ctx(app), PaymentsScreen::Premium);
    });
    check("business", 1, |app| {
        AppBusinessHost::open_overlay(&ctx(app))
    });
    check("bots", 1, |app| AppBotsHost::set_open(&ctx(app), true));
    check("statistics", 1, |app| {
        app.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::T);
        frames(app, 3);
        assert!(AppStatisticsHost::is_open(&app.ctx));
    });
}

#[test]
fn wallet_goes_back_page_by_page() {
    check("wallet", 1, |app| AppWalletHost::open(&ctx(app)));
    check("wallet: receive", 2, |app| {
        AppWalletHost::open(&ctx(app));
        frames(app, 4);
        click(app, "Receive");
    });
}

#[test]
fn export_and_themes() {
    check("export", 1, |app| {
        let mode = window(app).theme_mode();
        AppExportHost::open_full_export(&ctx(app), mode);
    });
    check("theme studio", 1, |app| {
        AppThemesHost::open(&ctx(app), None)
    });
    check("theme link", 1, |app| {
        AppThemesHost::open_theme_deep_link(&ctx(app), "blue", None);
    });
    check("theme link over the studio", 2, |app| {
        AppThemesHost::open(&ctx(app), None);
        frames(app, 3);
        AppThemesHost::open_theme_deep_link(&ctx(app), "blue", None);
    });
}

#[test]
fn stories() {
    check("a story", 1, |app| {
        assert!(app.state_mut().stories.open_first_story());
    });
    check("a new story", 1, |app| {
        app.state_mut().stories.open_composer()
    });
    check("drafts of stories", 1, |app| {
        app.state_mut().stories.open_drafts(false);
    });
}

fn question(title: &str) -> BoxKind {
    let tag = ConfirmTag::Custom(title.to_owned());
    BoxKind::Confirm(ConfirmBoxState::new(title, "Sure?", "Yes", tag))
}

fn push(app: &mut App, kind: BoxKind) {
    let ctx = ctx(app);
    let window = window(app);
    let colors = window.theme_manager().palette().clone();
    window.box_host_mut().push(&ctx, kind, &colors);
}

#[test]
fn boxes_and_layers_of_the_window() {
    check("a box", 1, |app| push(app, question("one")));
    check("two boxes opened at once", 2, |app| {
        push(app, question("one"));
        push(app, question("two"));
    });
    check("the main menu", 1, |app| window(app).open_main_menu());
    check("a box over the main menu", 2, |app| {
        window(app).open_main_menu();
        frames(app, 3);
        push(app, question("one"));
    });
    check("a box over a page", 2, |app| {
        AppPaymentsHost::open_screen(&ctx(app), PaymentsScreen::Stars);
        frames(app, 3);
        push(app, question("one"));
    });
    check("a note of the window", 1, |app| {
        window(app).open_proxy_settings()
    });
}

#[test]
fn settings_and_profile_over_the_window() {
    check("settings", 1, |app| window(app).open_settings());
    check("a page of the settings", 2, |app| {
        let session = window(app).session_mut().expect("session");
        session.show_settings(SettingsPage::Main);
        frames(app, 4);
        let settings = window(app).main_widget_mut().settings_mut();
        settings.expect("open").push_section(SettingsSection::Chat);
    });
    check("the search in the settings", 2, |app| {
        window(app).open_settings();
        frames(app, 4);
        tg_app::settings::main_page::set_settings_search_open(&ctx(app), true);
    });
    check("a box over the settings", 2, |app| {
        window(app).open_settings();
        frames(app, 4);
        push(app, question("one"));
    });
    check("the profile as a layer", 1, |app| {
        let session = window(app).session_mut().expect("session");
        session.show_peer_info_layer(CHAT);
    });
}

#[test]
fn the_media_viewer() {
    check("the viewer", 1, |app| {
        let list = history(app).list();
        let media = list
            .messages()
            .iter()
            .find(|m| matches!(m.media, Some(HistoryMedia::Photo(_))));
        let media = media.expect("a photo in the chat").id;
        window(app).open_history_media(CHAT, media, None);
    });
}

#[test]
fn boxes_of_the_chat() {
    check("a poll", 1, |app| {
        history(app).open_create_poll_box(CreatePollBoxState::new());
    });
    check("a list", 1, |app| history(app).open_create_todo_box());
    check("the time", 1, |app| {
        let mode = ScheduleBoxMode::ScheduleMessage;
        history(app).open_schedule_box(ScheduleBoxState::new(mode, NOW, false, "Mira"));
    });
    check("a translation", 1, |app| {
        let text = TextWithEntities::simple("Hallo");
        history(app).open_translate_box(TranslateBoxState::new(Some(CHAT), None, text, "en"));
    });
    check("the text helper", 1, |app| {
        let text = TextWithEntities::simple("Hallo");
        history(app).open_compose_ai_box(ComposeAiBoxState::new(text));
    });
    check("the text helper and a new style", 2, |app| {
        let mut state = ComposeAiBoxState::new(TextWithEntities::simple("Hallo"));
        state.tone_editor = Some(CreateAiToneBoxState::new_create());
        history(app).open_compose_ai_box(state);
    });
    check("about Cocoon", 1, |app| {
        history(app).open_about_cocoon_box()
    });
    check("self-destruction", 1, |app| {
        let kind = SelfDestructionBoxType::DefaultHistory;
        history(app).open_self_destruct_box(SelfDestructionBoxState::new(kind, 0));
    });
    check("the calendar", 1, |app| {
        history(app).open_calendar_box(CHAT, "Mira", NOW);
    });
    check("about sponsored messages", 1, |app| {
        history(app).open_about_sponsored_box();
    });
    check("a fact check", 1, |app| {
        history(app).open_edit_factcheck_box(CHAT, MsgId(1), None);
    });
    check("block from replies", 1, |app| {
        history(app).open_block_from_replies_modal(MsgId(1), "Theo");
    });
}

/// What is written in an article is kept as a draft, which is there in place of the field then. So
/// nothing is typed here.
#[test]
fn an_article() {
    let mut app = app();
    history(&mut app).open_rich_editor_compose(CHAT);
    frames(&mut app, 6);
    assert!(is_over(&app));
    escape(&mut app);
    assert!(!is_over(&app) && in_chat(&mut app) && has_side(&mut app));
    write(&mut app, "b");
    assert_eq!(field(&mut app), "b");
    escape(&mut app);
    assert!(!in_chat(&mut app));
}

/// The panel with emoji over the send files box: both have a field, and Escape takes the panel first.
#[test]
fn the_panel_over_the_send_files_box() {
    check("files", 1, |app| history(app).open_attach_box(false));
    check("files and the panel", 2, |app| {
        history(app).open_attach_box(false);
        frames(app, 6);
        let panel = window(app).main_widget_mut().tabbed_panel_mut();
        panel.show_immediate();
    });
}

fn message(app: &mut App) -> egui::Rect {
    let list = history(app).list();
    let shown = list.messages().iter().rev().find_map(|m| {
        let rect = list.last_painted_bubble_rect(m.id)?;
        (!m.is_service() && !m.text.is_empty()).then_some(rect)
    });
    shown.expect("a message on screen")
}

#[test]
fn menus() {
    check("the menu of a message", 1, |app| {
        let at = message(app).left_top() + Vec2::new(16.0, 12.0);
        right_click_at(app, at);
    });
    check("the menu of a chat in the list", 1, |app| {
        right_click_at(app, Pos2::new(240.0, 200.0));
    });
    check("the menu of the clip", 1, |app| click(app, "Attach"));
}

/// The question about a recording is a box too: nothing is typed under it, and Escape is "Cancel".
#[test]
fn the_question_about_a_recording() {
    let mut app = app();
    click(&mut app, "Record voice message");
    assert!(history(&mut app).has_recording());
    escape(&mut app);
    assert!(is_over(&app) && history(&mut app).has_recording());
    chat_is_deaf(&mut app, "the question");
    escape(&mut app);
    assert!(!is_over(&app) && history(&mut app).has_recording());
    assert!(in_chat(&mut app));
}

/// Every way to go back is the same step.
#[test]
fn the_other_keys_and_the_click_beside() {
    type Way = (&'static str, fn(&mut App));
    let ways: [Way; 4] = [
        ("Alt+Left", |app| press(app, Modifiers::ALT, Key::ArrowLeft)),
        ("the Close command", |app| {
            press(app, Modifiers::COMMAND, Key::W);
        }),
        ("the Back button", |app| {
            for pressed in [true, false] {
                app.input_mut().events.push(Event::PointerButton {
                    pos: Pos2::new(700.0, 400.0),
                    button: PointerButton::Extra1,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
                app.step();
            }
            frames(app, 10);
        }),
        ("a click beside", |app| {
            click_at(app, Pos2::new(8.0, 400.0));
            frames(app, 10);
        }),
    ];
    for (name, go) in ways {
        let mut app = app();
        AppPaymentsHost::open_screen(&app.ctx, PaymentsScreen::Stars);
        frames(&mut app, 4);
        push(&mut app, question("one"));
        frames(&mut app, 6);
        go(&mut app);
        assert!(window(&mut app).box_host().is_empty(), "{name}: the box");
        assert!(AppPaymentsHost::is_open(&app.ctx), "{name}: only the box");
        go(&mut app);
        assert!(!AppPaymentsHost::is_open(&app.ctx), "{name}: the page");
        assert!(in_chat(&mut app), "{name}: the chat stays");
    }
}

/// What was begun in the chat ends after everything over it, one by one.
#[test]
fn the_chat_after_what_lies_over_it() {
    let mut app = app();
    history(&mut app).open_chat_search();
    frames(&mut app, 4);
    AppPaymentsHost::open_screen(&app.ctx, PaymentsScreen::Stars);
    frames(&mut app, 4);
    push(&mut app, question("one"));
    frames(&mut app, 4);
    escape(&mut app);
    assert!(window(&mut app).box_host().is_empty() && AppPaymentsHost::is_open(&app.ctx));
    escape(&mut app);
    assert!(!AppPaymentsHost::is_open(&app.ctx) && history(&mut app).is_chat_search_open());
    escape(&mut app);
    assert!(!history(&mut app).is_chat_search_open() && in_chat(&mut app));
    escape(&mut app);
    assert!(!in_chat(&mut app));
}

/// The search of the list had the keyboard, not the field.
#[test]
fn the_keyboard_goes_back_to_the_search() {
    let mut app = app();
    let list = window(&mut app).main_widget_mut().dialogs_mut();
    let search = list.search_field_rect().expect("the search").center();
    click_at(&mut app, search);
    frames(&mut app, 3);
    write(&mut app, "mi");
    AppPaymentsHost::open_screen(&app.ctx, PaymentsScreen::Stars);
    frames(&mut app, 4);
    escape(&mut app);
    write(&mut app, "ra");
    let list = window(&mut app).main_widget_mut().dialogs_mut();
    assert_eq!(list.search_query, "mira");
    assert_eq!(field(&mut app), "");
}

/// The pages of the live client are drawn by its own host.
#[test]
fn pages_of_the_live_client() {
    let env = crate::live_tests_window_wiring::LiveTestEnv::boot(731_001, 731_002, 731_003);
    env.fake.enqueue_ok(
        tl_fns::users::GetFullUser::CONSTRUCTOR_ID,
        &crate::live_tests_window_wiring::sample_tl_user_full(731_001),
    );
    let (alice, mut workspace) = (env.alice_peer, env.workspace);
    let session = workspace.controller_mut().session_mut().expect("session");
    session.show_peer_history(alice, SectionShow::clear_stack(), MsgId::SHOW_AT_END);
    let mut live = crate::live_tests_window_wiring::build_live_harness(workspace);
    let steps = |live: &mut Harness<'static, LiveActiveWorkspace>, count| {
        (0..count).for_each(|_| live.step())
    };
    steps(&mut live, 4);
    let chat = |live: &Harness<'static, LiveActiveWorkspace>| {
        let session = live.state().controller().session().expect("session");
        session.active_peer()
    };
    let business = Modifiers::COMMAND | Modifiers::SHIFT;
    live.key_press_modifiers(business, Key::B);
    steps(&mut live, 4);
    assert!(live.state().business_open());
    // The same keys close it too.
    live.key_press_modifiers(business, Key::B);
    steps(&mut live, 4);
    assert!(!live.state().business_open());

    live.key_press_modifiers(business, Key::B);
    steps(&mut live, 4);
    let controller = live.state_mut().controller_mut();
    controller.open_link("tg://invoice?slug=live_inv_42");
    steps(&mut live, 4);
    assert!(live.state().payments_open() && live.state().business_open());
    live.key_press(Key::Escape);
    steps(&mut live, 4);
    assert!(!live.state().payments_open() && live.state().business_open());
    live.key_press(Key::Escape);
    steps(&mut live, 4);
    assert!(!live.state().business_open());
    assert_eq!(chat(&live), alice);
    live.key_press(Key::Escape);
    steps(&mut live, 4);
    assert_ne!(chat(&live), alice);
}

/// A poll and a list with something in them are closed with "Cancel" only
/// (`setCloseByEscape(!count)`).
#[test]
fn escape_does_not_throw_away_a_poll_or_a_list() {
    let mut app = app();
    let mut poll = CreatePollBoxState::new();
    poll.options[0] = "Tea".to_owned();
    history(&mut app).open_create_poll_box(poll);
    frames(&mut app, 4);
    escape(&mut app);
    assert!(is_over(&app) && in_chat(&mut app), "the poll");
    click(&mut app, "Cancel");
    assert!(!is_over(&app), "\"Cancel\" closes it");

    let mut list = tg_app::history::todo::TodoListAttachment::default();
    list.items.push(tg_app::history::todo::TodoTaskItem {
        id: 1,
        text: TextWithEntities::simple("Milk"),
        completed_by: None,
        completed_by_name: None,
        completion_date: 0,
    });
    history(&mut app).open_edit_todo_box(MsgId(1), &list);
    frames(&mut app, 4);
    escape(&mut app);
    assert!(is_over(&app) && in_chat(&mut app), "the list");
}

/// `EditCaptionBox`: `setCloseByOutsideClick(false)` once something was changed.
#[test]
fn a_click_beside_does_not_throw_away_a_caption() {
    let mut app = app();
    let list = history(&mut app).list();
    let photo = list.messages().iter();
    let photo = photo
        .into_iter()
        .find(|m| matches!(m.media, Some(HistoryMedia::Photo(_))));
    let photo = photo.expect("a photo").clone();
    history(&mut app).open_edit_caption_box(CHAT, &photo);
    frames(&mut app, 4);
    let field = app
        .query_all_by_role(egui::accesskit::Role::MultilineTextInput)
        .last()
        .expect("the caption")
        .rect()
        .center();
    click_at(&mut app, field);
    write(&mut app, "typed");
    click_at(&mut app, Pos2::new(8.0, 400.0));
    frames(&mut app, 6);
    assert!(is_over(&app), "it stays");
    escape(&mut app);
    assert!(!is_over(&app));
}

/// A small list has the keys until something else is clicked (`Ui::PopupMenu`).
#[test]
fn a_click_past_the_reactions_gives_the_keys_back() {
    let mut app = app();
    let at = Pos2::new(560.0, 120.0);
    let id = history(&mut app).list().messages()[0].id;
    history(&mut app).reactions_picker_mut().open(id, at);
    frames(&mut app, 4);
    assert!(is_over(&app));
    let field = history(&mut app).last_compose_rect().center();
    click_at(&mut app, field);
    frames(&mut app, 4);
    assert!(!is_over(&app));
    write(&mut app, "b");
    assert_eq!(self::field(&mut app), "b");
}

/// A panel with emoji that is open in the chat goes with the page that covers it.
#[test]
fn the_panel_of_the_chat_is_not_over_a_page() {
    let mut app = app();
    // In a window for two columns the panel floats over the chat.
    app.set_size(Vec2::new(860.0, 820.0));
    frames(&mut app, 4);
    let panel = window(&mut app).main_widget_mut().tabbed_panel_mut();
    panel.show_immediate();
    frames(&mut app, 4);
    assert!(!window(&mut app).main_widget_mut().tabbed_panel_docked());
    AppThemesHost::open(&ctx(&app), None);
    frames(&mut app, 6);
    assert!(is_over(&app));
    escape(&mut app);
    assert!(!is_over(&app) && in_chat(&mut app));
    let panel = window(&mut app).main_widget_mut().tabbed_panel_mut();
    assert!(!panel.is_open(), "the panel went with the page");
}

/// The third column of a wide window has room for one: the emoji take the place of the profile, and
/// the profile takes theirs (`HistoryWidget::toggleTabbedSelectorMode`).
#[test]
fn the_emoji_and_the_profile_take_turns_at_the_side() {
    let mut app = app();
    let panel = window(&mut app).main_widget_mut().tabbed_panel_mut();
    panel.show_immediate();
    frames(&mut app, 4);
    assert!(!has_side(&mut app));
    assert!(window(&mut app).main_widget_mut().tabbed_panel_docked());

    let session = window(&mut app).session_mut().expect("session");
    session.toggle_peer_info(CHAT);
    frames(&mut app, 4);
    assert!(has_side(&mut app));
    assert!(!window(&mut app).main_widget_mut().tabbed_panel_docked());
}

/// The search in the column at the side has Escape while it has the keyboard, not while one
/// writes in the chat.
#[test]
fn an_answer_ends_before_the_search_at_the_side() {
    let mut app = app();
    let tab = tg_app::info::SharedMediaTab::Links;
    let side = window(&mut app).main_widget_mut().third_info_mut();
    side.push_section(tg_app::info::InfoSection::SharedMedia { peer_id: CHAT, tab });
    frames(&mut app, 4);
    let buttons = app.query_all_by_label("Search").map(|b| b.rect().center());
    let button = buttons.max_by(|a, b| a.x.total_cmp(&b.x)).expect("search");
    click_at(&mut app, button);
    frames(&mut app, 4);
    let at_side = |app: &App| app.query_by_label("Exit search").is_some();
    assert!(at_side(&app));
    let compose = history(&mut app).compose_mut();
    compose.start_reply(MsgId(1), "Mira".to_owned(), "Hello".to_owned());
    let at = history(&mut app).last_compose_rect().center();
    click_at(&mut app, at);
    frames(&mut app, 4);
    escape(&mut app);
    assert_eq!(history(&mut app).compose_mut().reply_target().0, None);
    assert!(at_side(&app), "the search stays");
    let search = app.query_all_by_role(egui::accesskit::Role::TextInput);
    let search = search.max_by(|a, b| a.rect().left().total_cmp(&b.rect().left()));
    let at = search.expect("the field").rect().center();
    click_at(&mut app, at);
    frames(&mut app, 4);
    escape(&mut app);
    assert!(!at_side(&app) && in_chat(&mut app), "now the search");
}

/// The changes of a story are lost only after "Close".
#[test]
fn a_story_that_was_begun_is_closed_after_a_question() {
    let mut app = app();
    app.state_mut().stories.open_composer();
    frames(&mut app, 4);
    let story = app.state_mut().stories.composer_mut().expect("the box");
    story.caption_text = "Harbour".to_owned();
    frames(&mut app, 2);
    escape(&mut app);
    let caption = |app: &mut App| {
        let story = app.state_mut().stories.composer()?;
        Some(story.caption_text.clone())
    };
    assert_eq!(caption(&mut app).as_deref(), Some("Harbour"));
    escape(&mut app);
    assert_eq!(caption(&mut app).as_deref(), Some("Harbour"), "Cancel");
    escape(&mut app);
    let close = tg_lang::tr::lng_close();
    let buttons = app.query_all_by_label(&close);
    let middle = Pos2::new(680.0, 410.0);
    let button = buttons
        .map(|b| b.rect().center())
        .min_by(|a, b| a.distance(middle).total_cmp(&b.distance(middle)));
    click_at(&mut app, button.expect("the question"));
    frames(&mut app, 4);
    assert_eq!(caption(&mut app), None);
}

/// Where `text` is on the screen, for a button without a name.
fn painted(app: &App, text: &str) -> Pos2 {
    let mut shapes = app.output().shapes.iter();
    let at = shapes.find_map(|clipped| match &clipped.shape {
        egui::Shape::Text(shape) if shape.galley.text() == text => {
            Some(shape.visual_bounding_rect().center())
        }
        _ => None,
    });
    at.unwrap_or_else(|| panic!("no {text:?}"))
}

/// The story of somebody else.
fn open_story(app: &mut App) {
    let peer = tg_app::stories::mock_peers::KESTREL;
    assert!(app.state_mut().stories.open_story_by_id(peer, None));
    frames(app, 6);
}

/// `Controller::unfocusReply`: the first Escape leaves the field, and the text stays.
#[test]
fn escape_leaves_the_reply_to_a_story_first() {
    let mut app = app();
    open_story(&mut app);
    // The lowest field of the window.
    let reply = |app: &App| {
        let fields = app.query_all_by_role(egui::accesskit::Role::TextInput);
        let field = fields.max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
        let field = field.expect("the reply");
        (field.rect().center(), field.value())
    };
    let field = reply(&app).0;
    click_at(&mut app, field);
    write(&mut app, "Nice");
    escape(&mut app);
    assert!(is_over(&app), "the story is still there");
    escape(&mut app);
    assert!(!is_over(&app));
    open_story(&mut app);
    assert_eq!(reply(&app).1.as_deref(), Some("Nice"));
}

#[test]
fn a_click_past_the_menu_of_a_story_closes_only_the_menu() {
    let mut app = app();
    open_story(&mut app);
    let story = app.state_mut().stories.viewer_mut().controller().shown_id();
    let menu = painted(&app, "•••");
    let open = |app: &App| {
        let id = egui::Id::unique("story_viewer_header_menu");
        let layer = egui::LayerId::new(egui::Order::Tooltip, id);
        app.ctx.memory(|m| m.areas().is_visible(&layer))
    };
    for (name, at) in [
        ("beside", Pos2::new(8.0, 400.0)),
        ("the picture", Pos2::new(680.0, 450.0)),
        ("the button", menu),
    ] {
        click_at(&mut app, menu);
        frames(&mut app, 4);
        assert!(open(&app), "{name}");
        click_at(&mut app, at);
        frames(&mut app, 4);
        assert!(!open(&app), "{name}: the menu");
        let now = app.state_mut().stories.viewer_mut().controller().shown_id();
        assert_eq!(now, story, "{name}: the same story");
    }
    click_at(&mut app, menu);
    frames(&mut app, 4);
    escape(&mut app);
    assert!(!open(&app) && is_over(&app), "Escape: the menu first");
}

/// `Calls::ShowCallsBox` is an ordinary box.
#[test]
fn the_list_of_calls_is_a_box() {
    check("calls", 1, |app| {
        app.state_mut().calls.open_recent_calls();
    });
}
