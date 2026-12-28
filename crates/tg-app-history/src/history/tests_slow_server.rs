//! The chat view with a server that refuses or is slow: a click shows at once, a refusal takes it
//! back with a note, and the answer of a bot comes in a later frame.

use std::time::Duration;

use egui::Context;
use tg_app_core::history::backend::HistoryBackend;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_live::session::LiveSession;
use tg_tl::{Identifiable, enums as tl_enums, functions as tl_fns, types as tl_types};

use super::tests_tgb3161_corner_buttons::open_group_of_30;
use super::tests_wp79_live_history::{FakeRpcClient, render_frame, start_live_fixture};
use super::*;

pub(super) const SOON: Duration = Duration::from_secs(10);
pub(super) const TARGET: MsgId = MsgId(29);

pub(super) struct View {
    _runtime: tokio::runtime::Runtime,
    pub(super) rpc: FakeRpcClient,
    pub(super) live: LiveSession,
    pub(super) group: PeerId,
    pub(super) ctx: Context,
    pub(super) widget: HistoryWidget,
    pub(super) now: f64,
}

pub(super) fn open_chat() -> View {
    let (runtime, rpc, live, _, group) = start_live_fixture(100);
    open_group_of_30(&rpc);
    let mut view = View {
        _runtime: runtime,
        rpc,
        live,
        group,
        ctx: Context::default(),
        widget: HistoryWidget::new(),
        now: 1.0,
    };
    view.frame();
    view.frame();
    assert_eq!(view.widget.inner_mut().messages().len(), 30);
    view
}

impl View {
    pub(super) fn frame(&mut self) {
        self.now += 0.05;
        let (live, group) = (&mut self.live, self.group);
        render_frame(&self.ctx, &mut self.widget, live, group, self.now, true);
    }

    pub(super) fn click(&mut self, event: InnerEvent) {
        let info = self.live.peer_info(self.group).expect("group");
        let now_ms = (self.now * 1000.0) as u64;
        let ctx = self.ctx.clone();
        let action = self.widget.handle_inner_events(
            &ctx,
            vec![event],
            self.group,
            &info,
            None,
            &mut self.live,
            self.now,
            now_ms,
        );
        assert!(action.is_none());
    }

    pub(super) fn message(&self) -> HistoryMessage {
        let found = self.widget.find_loaded_message(TARGET);
        found.expect("loaded message").clone()
    }

    pub(super) fn toast(&self) -> Option<String> {
        self.widget
            .status_toast
            .as_ref()
            .map(|(text, _)| text.clone())
    }

    /// Frames until the note is on screen.
    pub(super) fn wait_for_toast(&mut self, wanted: &str) {
        let deadline = std::time::Instant::now() + SOON;
        while !self.toast().is_some_and(|toast| toast.contains(wanted)) {
            let now = self.toast();
            assert!(
                std::time::Instant::now() < deadline,
                "no “{wanted}”: {now:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
            self.frame();
        }
    }
}

#[test]
fn a_refused_reaction_shows_at_once_and_goes_back_with_a_note() {
    let mut view = open_chat();
    view.rpc.hold(true);
    view.click(InnerEvent::ToggleReaction {
        msg_id: TARGET,
        emoji: "👍".to_owned(),
    });
    assert_eq!(view.message().reactions.len(), 1, "before any answer");
    view.rpc.hold(false);
    // The server of the fixture refuses what no answer was queued for.
    view.wait_for_toast("The reaction was not changed.");
    view.frame();
    assert!(view.message().reactions.is_empty());
    assert_eq!(
        view.rpc
            .recorded_of::<tl_fns::messages::SendReaction>()
            .len(),
        1
    );
}

#[test]
fn a_refused_pin_shows_at_once_and_goes_back_with_a_note() {
    let mut view = open_chat();
    view.rpc.hold(true);
    view.click(InnerEvent::TogglePin {
        msg_id: TARGET,
        unpin: false,
    });
    assert!(view.message().is_pinned);
    view.rpc.hold(false);
    view.wait_for_toast("The message was not pinned.");
    view.frame();
    assert!(!view.message().is_pinned);
}

fn bot_button(view: &View) -> PendingHistoryCallback {
    let id = to_bot_full(FullMsgId {
        peer: view.group,
        msg: TARGET,
    });
    PendingHistoryCallback {
        msg_id: id,
        row: 0,
        col: 0,
        request: CallbackQueryRequest {
            peer_id: id.peer,
            msg_id: id.msg,
            is_game: false,
            data: Some(b"go".to_vec()),
            requires_password: false,
            ephemeral_id: None,
        },
        bot_id: view.group,
        bot_name: "Helper".to_owned(),
        bot_verified: false,
        bot_trusted_for_game: false,
        deliver_at_ms: 0,
    }
}

fn press(view: &mut View) {
    let item = bot_button(view);
    let (id, now) = (item.msg_id, view.now);
    let buttons = view.widget.inner.inline_kb_state_mut();
    buttons.set_loading(id, 0, 0, now);
    let request = BotRequest::Callback(item.request.clone());
    let waits_for = WaitsFor::Callback(item);
    let action = view.widget.ask_bot(request, waits_for, &mut view.live, now);
    assert!(action.is_none());
    assert_eq!(view.widget.bot_waits.len(), 1, "the window goes on");
    assert!(view.widget.inner.inline_kb_state_mut().is_loading(id, 0, 0));
}

#[test]
fn the_answer_of_a_bot_comes_in_a_later_frame() {
    let mut view = open_chat();
    view.rpc.enqueue_ok(
        tl_fns::messages::GetBotCallbackAnswer::CONSTRUCTOR_ID,
        &tl_enums::messages::BotCallbackAnswer::BotCallbackAnswer(
            tl_types::messages::BotCallbackAnswer {
                alert: false,
                has_url: false,
                native_ui: false,
                message: Some("Done for you".to_owned()),
                url: None,
                cache_time: 0,
            },
        ),
    );
    press(&mut view);
    view.wait_for_toast("Done for you");
    assert!(view.widget.bot_waits.is_empty());
    let id = bot_button(&view).msg_id;
    assert!(!view.widget.inner.inline_kb_state_mut().is_loading(id, 0, 0));
}

#[test]
fn a_bot_that_does_not_answer_is_told() {
    let mut view = open_chat();
    press(&mut view);
    view.wait_for_toast("The bot did not answer.");
    assert!(view.widget.bot_waits.is_empty());
}

fn password_button(view: &View) -> PendingHistoryCallback {
    let mut item = bot_button(view);
    item.request.requires_password = true;
    item
}

fn asked<R: Identifiable + tg_tl::Deserializable>(view: &View) -> usize {
    view.rpc.recorded_of::<R>().len()
}

/// Frames until the request went out and its answer was looked at.
fn answered<R: Identifiable + tg_tl::Deserializable>(view: &mut View) {
    let deadline = std::time::Instant::now() + SOON;
    while asked::<R>(view) == 0 {
        assert!(std::time::Instant::now() < deadline, "not asked");
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(5));
        view.frame();
    }
}

/// Somebody types the password for one bot, and another button answers.
#[test]
fn an_answer_does_not_change_the_box_someone_types_into() {
    let mut view = open_chat();
    let first = password_button(&view);
    view.widget.bot_modal = Some(BotModalBox::CallbackPassword {
        request: first.request.clone(),
        password_input: "secre".to_owned(),
        error: None,
    });
    let mut second = password_button(&view);
    second.request.data = Some(b"other".to_vec());
    let request = BotRequest::CallbackWithoutPassword(second.request.clone());
    let waits_for = WaitsFor::NeedsPassword(second);
    let now = view.now;
    view.widget.ask_bot(request, waits_for, &mut view.live, now);
    answered::<tl_fns::messages::GetBotCallbackAnswer>(&mut view);
    let is_for = |view: &View, wanted: &CallbackQueryRequest| {
        matches!(&view.widget.bot_modal, Some(BotModalBox::CallbackPassword { request, .. })
            if request == wanted)
    };
    assert!(is_for(&view, &first.request), "{:?}", view.widget.bot_modal);
    // It is handled when the box is closed.
    view.widget.bot_modal = None;
    view.frame();
    assert!(view.widget.bot_waits.is_empty());
}

/// The chat was left: its password box does not open over another one.
#[test]
fn a_password_box_does_not_open_over_another_chat() {
    let mut view = open_chat();
    let item = password_button(&view);
    let request = BotRequest::CallbackWithoutPassword(item.request.clone());
    let now = view.now;
    view.widget
        .ask_bot(request, WaitsFor::NeedsPassword(item), &mut view.live, now);
    view.widget.active_peer = PeerId(1);
    let deadline = std::time::Instant::now() + SOON;
    while !view.widget.bot_waits.is_empty() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
        let action = view.widget.take_bot_answers(&mut view.live, now);
        assert!(action.is_none());
    }
    assert_eq!(asked::<tl_fns::messages::GetBotCallbackAnswer>(&view), 1);
    assert!(
        view.widget.bot_modal.is_none(),
        "{:?}",
        view.widget.bot_modal
    );
}

#[test]
fn a_login_button_pressed_twice_asks_once() {
    let mut view = open_chat();
    let id = bot_button(&view).msg_id;
    let source = UrlAuthSource::Button {
        peer_id: id.peer,
        msg_id: id.msg,
        button_id: 1,
        url: "https://example.com/login".to_owned(),
    };
    let now = view.now;
    for _ in 0..2 {
        let action =
            view.widget
                .begin_bot_url_auth(source.clone(), "Helper", None, &mut view.live, now);
        assert!(action.is_none());
    }
    answered::<tl_fns::messages::RequestUrlAuth>(&mut view);
    assert_eq!(asked::<tl_fns::messages::RequestUrlAuth>(&view), 1);
}

#[test]
fn a_game_pressed_twice_asks_once() {
    let mut view = open_chat();
    view.click(InnerEvent::PlayGame(TARGET));
    view.click(InnerEvent::PlayGame(TARGET));
    for _ in 0..8 {
        view.frame();
    }
    answered::<tl_fns::messages::GetBotCallbackAnswer>(&mut view);
    assert_eq!(asked::<tl_fns::messages::GetBotCallbackAnswer>(&view), 1);
}

/// The button turns a moment before its request goes out; leaving the chat then must not lose it.
#[test]
fn a_button_pressed_just_before_the_chat_is_left_still_reaches_the_bot() {
    let mut view = open_chat();
    view.click(InnerEvent::PlayGame(TARGET));
    view.widget.reset_bot_state_for_peer(view.group, &view.live);
    for _ in 0..8 {
        view.frame();
    }
    answered::<tl_fns::messages::GetBotCallbackAnswer>(&mut view);
}
