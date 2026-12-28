//! The Business pages while the server is slow, refuses or does not answer.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use egui::Vec2;
use egui_kittest::{Harness, kittest::Queryable};
use tg_app_core::stand_in::theme::Palette;

use super::backend::BusinessBackend;
use super::mock::MockBusinessBackend;
use super::model::*;
use super::work::Task;
use super::{BusinessScreen, BusinessScreenHost};

const REFUSAL: &str = "RPC error 400: CHAT_ADMIN_REQUIRED";

#[derive(Default)]
struct State {
    is_held: bool,
    refuses: bool,
    has_no_bots: bool,
    has_no_links: bool,
    /// Changes are done, but their answers are lost.
    loses_answers: bool,
    asked: Vec<String>,
}

/// Lets the test decide when and how the server answers.
#[derive(Clone, Default)]
struct Gate(Arc<(Mutex<State>, Condvar)>);

impl Gate {
    fn set<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let result = f(&mut self.0.0.lock().expect("state"));
        self.0.1.notify_all();
        result
    }

    fn hold(&self, is_held: bool) {
        self.set(|state| state.is_held = is_held);
    }

    fn refuse(&self, refuses: bool) {
        self.set(|state| state.refuses = refuses);
    }

    fn count(&self, name: &str) -> usize {
        self.set(|state| state.asked.iter().filter(|a| a.starts_with(name)).count())
    }

    fn pass(&self, name: impl Into<String>) -> Result<(), String> {
        self.set(|state| state.asked.push(name.into()));
        let mut state = self.0.0.lock().expect("state");
        while state.is_held {
            state = self.0.1.wait(state).expect("state");
        }
        if state.refuses {
            return Err(REFUSAL.to_owned());
        }
        Ok(())
    }
}

struct Server {
    gate: Gate,
    memory: MockBusinessBackend,
}

impl Server {
    /// The answer to a change that was made.
    fn answer<T>(&self, made: Result<T, String>) -> Result<T, String> {
        if self.gate.set(|state| state.loses_answers) {
            return Err("request timed out after 10s".to_owned());
        }
        made
    }
}

impl BusinessBackend for Server {
    fn asks_a_server(&self) -> bool {
        true
    }
    fn load_overview(&self) -> Result<BusinessOverviewSnapshot, String> {
        self.gate.pass("overview")?;
        let mut overview = self.memory.load_overview()?;
        if self.gate.set(|state| state.has_no_bots) {
            overview.missing = vec![BusinessFeatureKey::BusinessBots];
            overview.chatbots = ChatbotsSettings::default();
        }
        if self.gate.set(|state| state.has_no_links) {
            overview.missing = vec![BusinessFeatureKey::ChatLinks];
            overview.chat_links = Vec::new();
        }
        Ok(overview)
    }
    fn set_premium_enabled(&mut self, enabled: bool) -> Result<(), String> {
        self.memory.set_premium_enabled(enabled)
    }
    fn set_sponsored_disabled(&mut self, disabled: bool) -> Result<(), String> {
        self.gate.pass(format!("sponsored {disabled}"))?;
        self.memory.set_sponsored_disabled(disabled)
    }
    fn save_working_hours(&mut self, hours: WorkingHours) -> Result<(), String> {
        self.gate.pass(format!("hours {}", hours.is_enabled()))?;
        let made = self.memory.save_working_hours(hours);
        self.answer(made)
    }
    fn save_location(&mut self, location: BusinessLocation) -> Result<(), String> {
        self.gate.pass(format!("location {}", location.address))?;
        self.memory.save_location(location)
    }
    fn save_chat_intro(&mut self, intro: ChatIntro) -> Result<(), String> {
        self.gate.pass("intro")?;
        self.memory.save_chat_intro(intro)
    }
    fn save_greeting_settings(&mut self, settings: GreetingSettings) -> Result<(), String> {
        self.gate.pass("greeting")?;
        let made = self.memory.save_greeting_settings(settings);
        self.answer(made)
    }
    fn save_away_settings(&mut self, settings: AwaySettings) -> Result<(), String> {
        self.gate.pass("away")?;
        self.memory.save_away_settings(settings)
    }
    fn search_business_bots(&self, query: &str) -> BotSearchResult {
        let _ = self.gate.pass(format!("bots {query}"));
        self.memory.search_business_bots(query)
    }
    fn save_chatbots(&mut self, settings: ChatbotsSettings) -> Result<(), String> {
        self.gate.pass("chatbots")?;
        let made = self.memory.save_chatbots(settings);
        self.answer(made)
    }
    fn emplace_shortcut(&mut self, name: &str) -> Result<QuickReplyShortcut, String> {
        self.gate.pass("new shortcut")?;
        self.memory.emplace_shortcut(name)
    }
    fn rename_shortcut(
        &mut self,
        id: BusinessShortcutId,
        name: &str,
    ) -> Result<QuickReplyShortcut, String> {
        self.gate.pass("rename")?;
        self.memory.rename_shortcut(id, name)
    }
    fn remove_shortcut(&mut self, id: BusinessShortcutId) -> Result<(), String> {
        self.gate.pass("remove shortcut")?;
        self.memory.remove_shortcut(id)
    }
    fn add_shortcut_message(
        &mut self,
        id: BusinessShortcutId,
        text: &str,
        attachment: QuickReplyAttachment,
    ) -> Result<QuickReplyMessage, String> {
        self.gate.pass(format!("add message {text}"))?;
        self.memory.add_shortcut_message(id, text, attachment)
    }
    fn edit_shortcut_message(
        &mut self,
        id: BusinessShortcutId,
        message: i32,
        text: &str,
    ) -> Result<QuickReplyMessage, String> {
        self.gate.pass("edit message")?;
        self.memory.edit_shortcut_message(id, message, text)
    }
    fn delete_shortcut_message(
        &mut self,
        id: BusinessShortcutId,
        message: i32,
    ) -> Result<(), String> {
        self.gate.pass("delete message")?;
        self.memory.delete_shortcut_message(id, message)
    }
    fn create_chat_link(&mut self, title: &str, message: &str) -> Result<BusinessChatLink, String> {
        self.gate.pass("create link")?;
        let made = self.memory.create_chat_link(title, message);
        self.answer(made)
    }
    fn edit_chat_link(
        &mut self,
        link: &str,
        title: &str,
        message: &str,
    ) -> Result<BusinessChatLink, String> {
        self.gate.pass("edit link")?;
        self.memory.edit_chat_link(link, title, message)
    }
    fn delete_chat_link(&mut self, link: &str) -> Result<(), String> {
        self.gate.pass("delete link")?;
        self.memory.delete_chat_link(link)
    }
    fn set_emoji_status(&mut self, status: ActiveEmojiStatus) -> Result<(), String> {
        self.gate.pass("status")?;
        self.memory.set_emoji_status(status)
    }
    fn leave_inactive_channels(&mut self, ids: &[i64]) -> Result<usize, String> {
        self.gate.pass("leave")?;
        self.memory.leave_inactive_channels(ids)
    }
    fn revoke_public_link(&mut self, id: i64) -> Result<(), String> {
        self.gate.pass("revoke")?;
        self.memory.revoke_public_link(id)
    }
}

type Window = Harness<'static, BusinessScreenHost>;

fn open(gate: &Gate) -> Window {
    let host = BusinessScreenHost::new(Box::new(Server {
        gate: gate.clone(),
        memory: MockBusinessBackend::new(),
    }));
    let mut window = Harness::builder()
        .with_size(Vec2::new(620.0, 1500.0))
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, host: &mut BusinessScreenHost| {
                host.show(ui, &Palette::day(), true);
            },
            host,
        );
    window.step();
    window
}

/// The pages of `gate`, loaded, on `screen`.
fn open_on(gate: &Gate, screen: BusinessScreen) -> Window {
    let mut window = open(gate);
    quiet(&mut window);
    window.state_mut().select_screen(screen);
    quiet(&mut window);
    window
}

/// Draws until `done`.
fn until(window: &mut Window, what: &str, done: impl Fn(&BusinessScreenHost) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(window.state()) {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(2));
        window.step();
    }
}

fn quiet(window: &mut Window) {
    until(window, "every answer is taken", |host| host.asks.is_quiet());
    window.step();
}

fn told(window: &Window) -> Option<String> {
    let toast = window.state().toast_message.as_ref();
    toast.map(|(text, _)| text.clone())
}

fn told_failure(window: &Window) {
    let text = told(window).expect("a note");
    assert!(!text.contains("RPC error"), "{text}");
}

#[test]
fn the_pages_open_before_the_overview_comes_and_ask_again_when_it_fails() {
    let gate = Gate::default();
    gate.hold(true);
    let mut window = open(&gate);
    let loading = tg_lang::tr::lng_profile_loading();
    assert!(window.query_by_label(&loading).is_some());
    gate.refuse(true);
    gate.hold(false);
    quiet(&mut window);
    let failed = "Not loaded. Trying again soon.";
    assert!(window.query_by_label(failed).is_some());
    assert_eq!(gate.count("overview"), 1, "not at once");
    gate.refuse(false);
    until(&mut window, "it is asked for again", |host| {
        host.load.is_here
    });
    window.step();
    assert!(window.query_by_label(failed).is_none());
    assert!(!window.state().snapshot.shortcuts.is_empty());
}

#[test]
fn a_bot_the_server_did_not_tell_is_not_shown_as_no_bot() {
    let gate = Gate::default();
    gate.set(|state| state.has_no_bots = true);
    let mut window = open(&gate);
    quiet(&mut window);
    window.state_mut().push_screen(BusinessScreen::Chatbots);
    window.step();
    assert!(
        window
            .query_by_label("Not loaded. Trying again soon.")
            .is_some()
    );
    assert!(window.query_by_label("Connect a Business Bot").is_none());
    gate.set(|state| state.has_no_bots = false);
    until(&mut window, "it comes", |host| {
        host.snapshot.missing.is_empty()
    });
    let host = window.state();
    assert_eq!(host.chatbots_view.settings, host.snapshot.chatbots);
}

#[test]
fn a_place_is_saved_once_and_stays_in_the_form_when_it_is_refused() {
    let gate = Gate::default();
    let mut window = open_on(&gate, BusinessScreen::Location);
    window.state_mut().location_view.location.address = "Main street 1".to_owned();
    gate.hold(true);
    gate.refuse(true);
    for _ in 0..2 {
        let host = window.state_mut();
        let place = host.location_view.location.clone();
        super::location_intro::save_location(&mut host.asks, place, None);
        window.step();
    }
    gate.hold(false);
    quiet(&mut window);
    assert_eq!(gate.count("location"), 1);
    assert_eq!(
        window.state().location_view.location.address,
        "Main street 1"
    );
    told_failure(&window);

    // Removed, and refused: it is shown again.
    let host = window.state_mut();
    let shown = std::mem::take(&mut host.location_view.location);
    let none = BusinessLocation::default();
    super::location_intro::save_location(&mut host.asks, none, Some(shown));
    quiet(&mut window);
    assert_eq!(
        window.state().location_view.location.address,
        "Main street 1"
    );

    gate.refuse(false);
    let host = window.state_mut();
    let place = host.location_view.location.clone();
    super::location_intro::save_location(&mut host.asks, place, None);
    quiet(&mut window);
    assert_eq!(told(&window).as_deref(), Some("Business location saved."));
    let known = &window.state().snapshot.details.location;
    assert_eq!(
        known.address, "Main street 1",
        "the pages show what the server has"
    );
}

#[test]
fn a_refused_switch_goes_back_and_the_last_of_several_counts() {
    let gate = Gate::default();
    let mut window = open_on(&gate, BusinessScreen::WorkingHours);
    let is_shown = |window: &Window| window.state().working_hours_view.enabled;
    assert!(is_shown(&window));
    gate.hold(true);
    window.get_by_label_contains("Show Opening Hours").click();
    window.step();
    window.step();
    assert!(!is_shown(&window), "at once");
    gate.refuse(true);
    gate.hold(false);
    quiet(&mut window);
    assert!(is_shown(&window), "the server still shows the hours");
    told_failure(&window);

    gate.refuse(false);
    gate.hold(true);
    for _ in 0..3 {
        window.get_by_label_contains("Show Opening Hours").click();
        window.step();
        window.step();
    }
    gate.hold(false);
    quiet(&mut window);
    assert!(!is_shown(&window));
    assert!(!window.state().snapshot.details.hours.is_enabled());
}

#[test]
fn a_message_that_was_not_added_stays_in_the_field() {
    let gate = Gate::default();
    let mut window = open_on(&gate, BusinessScreen::QuickReplies);
    let shortcuts = &window.state().quick_replies_view.shortcuts;
    let id = *shortcuts.keys().next().expect("a shortcut");
    let count = shortcuts[&id].messages.len();
    let view = &mut window.state_mut().quick_replies_view;
    view.open_shortcut(id);
    view.editor_message_draft = "We are open".to_owned();
    let add = |window: &mut Window| {
        let host = window.state_mut();
        let text = host.quick_replies_view.editor_message_draft.clone();
        let none = QuickReplyAttachment::None;
        super::quick_replies::add_message(&mut host.asks, id, text, none);
        window.step();
    };
    gate.hold(true);
    gate.refuse(true);
    add(&mut window);
    add(&mut window);
    assert!(window.state().asks.is_busy(Task::AddMessage(id)));
    gate.hold(false);
    quiet(&mut window);
    assert_eq!(gate.count("add message"), 1);
    let view = &window.state().quick_replies_view;
    assert_eq!(view.editor_message_draft, "We are open");
    told_failure(&window);

    // The next text was typed while the first one was on its way.
    gate.refuse(false);
    gate.hold(true);
    add(&mut window);
    let view = &mut window.state_mut().quick_replies_view;
    view.editor_message_draft = "Until six".to_owned();
    gate.hold(false);
    quiet(&mut window);
    let view = &window.state().quick_replies_view;
    assert_eq!(view.editor_message_draft, "Until six");
    assert_eq!(view.shortcuts[&id].messages.len(), count + 1);
}

#[test]
fn only_what_was_typed_last_is_looked_for_after_a_slow_answer() {
    let gate = Gate::default();
    let mut window = open(&gate);
    quiet(&mut window);
    gate.hold(true);
    for query in ["@D", "@Desk", "@DeskAssistBot"] {
        let host = window.state_mut();
        host.chatbots_view.username_query = query.to_owned();
        super::automations::search_bot(&mut host.asks, query.to_owned());
        window.step();
    }
    gate.hold(false);
    quiet(&mut window);
    assert_eq!(gate.count("bots"), 2);
    let found = &window.state().chatbots_view.search_result;
    assert_eq!(found.bots[0].username, "DeskAssistBot");
}

#[test]
fn a_refused_status_goes_back_to_the_one_the_server_has() {
    let gate = Gate::default();
    let mut window = open_on(&gate, BusinessScreen::EmojiStatus);
    let before = window.state().snapshot.emoji_status.clone();
    let ids: Vec<u64> = window
        .state()
        .snapshot
        .emoji_statuses
        .iter()
        .map(|s| s.id)
        .collect();
    gate.hold(true);
    gate.refuse(true);
    for id in ids.into_iter().take(2) {
        let status = ActiveEmojiStatus {
            status_id: Some(id),
            ..before.clone()
        };
        let host = window.state_mut();
        host.snapshot.emoji_status = status.clone();
        super::premium::save_status(&mut host.asks, status, "Set.".to_owned());
    }
    window.step();
    gate.hold(false);
    quiet(&mut window);
    assert_eq!(gate.count("status"), 2);
    assert_eq!(window.state().snapshot.emoji_status, before);
}

#[test]
fn a_failure_after_the_pages_were_closed_is_told_once_and_another_account_hears_nothing() {
    let gate = Gate::default();
    let mut window = open_on(&gate, BusinessScreen::Hub);
    gate.hold(true);
    gate.refuse(true);
    let was_hidden = window.state().snapshot.sponsored_disabled;
    window.state_mut().save_sponsored(!was_hidden);
    gate.hold(false);
    // Closed: the window only takes the answers.
    let host = window.state_mut();
    let deadline = Instant::now() + Duration::from_secs(30);
    let text = loop {
        host.settle();
        if let Some(text) = host.take_late_failure() {
            break text;
        }
        assert!(Instant::now() < deadline, "the failure is told");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(!text.contains("RPC error"), "{text}");
    assert_eq!(host.take_late_failure(), None);
    assert_eq!(host.snapshot.sponsored_disabled, was_hidden);

    // The account is left with two changes on their way: both are still sent.
    let gate = Gate::default();
    let mut left = open_on(&gate, BusinessScreen::Hub);
    gate.hold(true);
    left.state_mut().save_sponsored(true);
    left.state_mut().save_sponsored(false);
    drop(left);
    gate.hold(false);
    let deadline = Instant::now() + Duration::from_secs(30);
    while gate.count("sponsored") < 2 {
        assert!(Instant::now() < deadline, "both are sent");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn first_bot() -> BusinessBotCandidate {
    let found = MockBusinessBackend::new().search_business_bots("@DeskAssistBot");
    found.bots[0].clone()
}

/// The bot was connected and the answer was lost: it reads the chats, and the page has to say so.
#[test]
fn a_save_without_an_answer_shows_what_the_server_made_of_it() {
    let gate = Gate::default();
    let mut window = open_on(&gate, BusinessScreen::Chatbots);
    let bot = first_bot();
    let host = window.state_mut();
    let before = host.chatbots_view.settings.clone();
    host.chatbots_view.settings.bot = Some(bot.clone());
    gate.set(|state| state.loses_answers = true);
    let view = &host.chatbots_view;
    view.save(&mut host.asks, Some(before), "Connected.".to_owned());
    quiet(&mut window);
    let shown = |window: &Window| {
        let bot = window.state().chatbots_view.settings.bot.as_ref();
        bot.map(|bot| bot.id)
    };
    assert_eq!(shown(&window), Some(bot.id));

    // The greeting: switched off, done, no answer.
    window.state_mut().select_screen(BusinessScreen::Greeting);
    quiet(&mut window);
    let was_on = window.state().greeting_view.enabled;
    window
        .get_by_label_contains("Send Greeting Message")
        .click();
    window.step();
    quiet(&mut window);
    assert_eq!(window.state().greeting_view.enabled, !was_on);
}

/// One list does not come any more: what is known of it stays, with what was typed.
#[test]
fn a_part_that_fails_once_does_not_take_away_what_was_typed() {
    let gate = Gate::default();
    let mut window = open_on(&gate, BusinessScreen::ChatLinks);
    let count = window.state().chat_links_view.links.len();
    assert!(count > 0);
    window.state_mut().chat_links_view.draft = Some(super::automations::ChatLinkDraft {
        editing_url: None,
        title: "Shop".to_owned(),
        message: "Hello".to_owned(),
    });
    gate.set(|state| state.has_no_links = true);
    window.state_mut().reopened();
    quiet(&mut window);
    assert!(window.state().snapshot.missing.is_empty());
    assert_eq!(window.state().chat_links_view.links.len(), count);
    gate.set(|state| state.has_no_links = false);
    window.state_mut().reopened();
    quiet(&mut window);
    let draft = window.state().chat_links_view.draft.as_ref();
    assert_eq!(draft.map(|draft| draft.title.as_str()), Some("Shop"));
}

/// The link was made and the answer was lost: it is in the list, so nobody makes it twice.
#[test]
fn a_link_that_was_made_without_an_answer_is_listed() {
    let gate = Gate::default();
    let mut window = open_on(&gate, BusinessScreen::ChatLinks);
    let count = window.state().chat_links_view.links.len();
    gate.set(|state| state.loses_answers = true);
    let draft = super::automations::ChatLinkDraft {
        editing_url: None,
        title: "Shop".to_owned(),
        message: "Hello".to_owned(),
    };
    let host = window.state_mut();
    host.chat_links_view.draft = Some(draft.clone());
    super::automations::save_link(&mut host.asks, draft);
    quiet(&mut window);
    let view = &window.state().chat_links_view;
    assert_eq!(view.links.len(), count + 1);
    assert!(view.draft.is_some(), "what was typed stays");
}

/// The greeting is switched on before its message is written: it is saved with the message.
#[test]
fn a_greeting_that_waits_for_its_message_is_saved_with_it() {
    let gate = Gate::default();
    let mut window = open_on(&gate, BusinessScreen::Greeting);
    let host = window.state_mut();
    host.greeting_view.enabled = false;
    host.greeting_view.save(&mut host.asks, false);
    quiet(&mut window);
    let id = super::quick_replies::shortcut_id_by_name(&window.state().snapshot.shortcuts, "hello");
    if let Some(id) = id {
        window.state_mut().asks.ask(
            Task::Shortcut(id),
            move |b| b.remove_shortcut(id),
            |_, _, _| None,
        );
        quiet(&mut window);
    }
    let host = window.state_mut();
    host.greeting_view.settings.shortcut_id = 0;
    host.greeting_view.enabled = true;
    host.greeting_view.save(&mut host.asks, false);
    quiet(&mut window);
    assert_eq!(gate.count("greeting"), 1, "there is no message yet");
    let host = window.state_mut();
    host.asks.ask(
        Task::NewShortcut,
        |backend| {
            let shortcut = backend.emplace_shortcut("hello").expect("a shortcut");
            let none = QuickReplyAttachment::None;
            backend
                .add_shortcut_message(shortcut.id, "Welcome", none)
                .expect("a message");
        },
        |_, (), _| None,
    );
    quiet(&mut window);
    assert_eq!(gate.count("greeting"), 2);
    assert!(window.state().snapshot.greeting.is_enabled());
}

#[test]
fn the_program_waits_for_a_save_and_not_for_the_overview() {
    let gate = Gate::default();
    let mut window = open_on(&gate, BusinessScreen::WorkingHours);
    gate.hold(true);
    let host = window.state_mut();
    host.reopened();
    host.save_sponsored(true);
    host.reopened();
    let overviews = || gate.count("overview");
    let deadline = Instant::now() + Duration::from_secs(30);
    let before = overviews();
    assert!(!host.finish(Duration::from_millis(50)), "it is held");
    gate.hold(false);
    assert!(host.finish(Duration::from_secs(20)));
    assert!(Instant::now() < deadline);
    assert_eq!(gate.count("sponsored"), 1);
    assert!(overviews() <= before + 1);
}

/// Another device changed the bot and the hours: an open page that nobody changed shows it.
#[test]
fn the_pages_take_over_what_another_device_changed() {
    let gate = Gate::default();
    let mut window = open_on(&gate, BusinessScreen::Chatbots);
    let bot = first_bot();
    let other = ChatbotsSettings {
        bot: Some(bot.clone()),
        ..window.state().chatbots_view.settings.clone()
    };
    window.state_mut().asks.ask(
        Task::RevokeLink,
        move |backend| {
            backend.save_chatbots(other).expect("saved");
            backend
                .save_working_hours(WorkingHours::default())
                .expect("saved");
        },
        |_, (), _| None,
    );
    window.state_mut().reopened();
    quiet(&mut window);
    let host = window.state();
    let shown = host.chatbots_view.settings.bot.as_ref().map(|bot| bot.id);
    assert_eq!(shown, Some(bot.id));
    assert!(!host.working_hours_view.enabled);
}
