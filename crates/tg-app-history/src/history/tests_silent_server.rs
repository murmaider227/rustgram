//! A server that does not answer: every page opens at once, says that it loads, and after the
//! failure that it could not be loaded. The live session is behind the window here.

use std::time::{Duration, Instant};

use egui::{CentralPanel, Context, Frame, RawInput, Rect, Shape, pos2, vec2};
use tg_app_core::core_types::drawing_thread;
use tg_app_core::stand_in::strings::EnglishStrings;
use tg_app_core::stand_in::theme::Palette;
use tg_app_core::stand_in::types::{MsgId, PeerId};
use tg_app_live::session::LiveSession;
use tg_data::ChannelFlags;

use super::HistoryWidget;
use super::sections_ui::HistorySectionKind;
use super::tests_wp79_live_history::{FakeRpcClient, start_live_fixture};

thread_local! {
    /// Requests this thread waited for while it painted.
    static WAITED: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn note(request: &'static str) {
    WAITED.with_borrow_mut(|waited| waited.push(request));
}

struct View {
    live: LiveSession,
    ctx: Context,
    widget: HistoryWidget,
    now: f64,
}

fn texts(shape: &Shape, found: &mut String) {
    match shape {
        Shape::Text(text) => {
            found.push_str(text.galley.text());
            found.push('|');
        }
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, found)),
        _ => {}
    }
}

impl View {
    /// Paints a frame half a second after the last one; returns what is written in it.
    fn frame(&mut self, peer: PeerId) -> String {
        self.now += 0.5;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(720.0, 520.0))),
            time: Some(self.now),
            focused: true,
            ..RawInput::default()
        };
        let (live, widget) = (&mut self.live, &mut self.widget);
        let palette = Palette::day();
        drawing_thread::mark(true);
        let mut out = self.ctx.run_ui(input, |ui| {
            CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                let _ = widget.show_with_backend(
                    ui,
                    peer,
                    live,
                    false,
                    false,
                    false,
                    &palette,
                    &EnglishStrings,
                );
            });
        });
        drawing_thread::mark(false);
        out.textures_delta.clear();
        let mut found = String::new();
        for shape in &out.shapes {
            texts(&shape.shape, &mut found);
        }
        found
    }

    /// Frames until `wanted` is written in one.
    fn wait_for(&mut self, peer: PeerId, wanted: &str, page: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let found = self.frame(peer);
            if found.contains(wanted) {
                return;
            }
            let waited = WAITED.with_borrow(Vec::clone);
            assert!(
                Instant::now() < deadline,
                "{page}: no “{wanted}” in {found}, waited for {waited:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn forum() -> (tokio::runtime::Runtime, FakeRpcClient, View, PeerId) {
    let (runtime, rpc, live, _, group) = start_live_fixture(100);
    live.write_session(|s| {
        let group = s.channel_mut(tg_data::ChannelId(601)).expect("the group");
        group.flags |= ChannelFlags::FORUM;
    });
    let view = View {
        live,
        ctx: Context::default(),
        widget: HistoryWidget::new(),
        now: 1.0,
    };
    (runtime, rpc, view, group)
}

fn pages(peer_id: PeerId) -> Vec<(&'static str, HistorySectionKind)> {
    let topic = MsgId(5);
    vec![
        ("chat", HistorySectionKind::Main(peer_id)),
        ("topics", HistorySectionKind::ForumTopics { peer_id }),
        (
            "topic",
            HistorySectionKind::ForumTopicHistory {
                peer_id,
                topic_root_id: topic,
            },
        ),
        (
            "comments",
            HistorySectionKind::Replies {
                peer_id,
                root_msg_id: topic,
            },
        ),
        ("saved chats", HistorySectionKind::SavedSublists { peer_id }),
        (
            "saved chat",
            HistorySectionKind::SavedSublistHistory {
                peer_id,
                sublist_peer_id: PeerId::from_user(301),
            },
        ),
        (
            "pinned",
            HistorySectionKind::Pinned {
                peer_id,
                topic_root_id: None,
            },
        ),
        (
            "pinned in a topic",
            HistorySectionKind::Pinned {
                peer_id,
                topic_root_id: Some(topic),
            },
        ),
        (
            "scheduled",
            HistorySectionKind::Scheduled {
                peer_id,
                topic_root_id: None,
            },
        ),
    ]
}

#[test]
fn every_page_opens_at_once_and_says_how_it_goes() {
    let loading = tg_lang::tr::lng_contacts_loading();
    let failed = "could not be loaded";
    drawing_thread::watch(note);
    let mut waited = Vec::new();
    let all: Vec<_> = pages(PeerId(0)).iter().map(|(name, _)| *name).collect();
    for name in all.into_iter().chain(["direct messages"]) {
        let (_runtime, rpc, mut view, group) = forum();
        rpc.hold(true);
        match pages(group).into_iter().find(|(page, _)| *page == name) {
            Some((_, page)) => view.widget.open_section(page),
            None => view.widget.open_monoforum_section(group, "Channel", true),
        }
        view.wait_for(group, &loading, name);
        // What nothing was queued for is refused now.
        rpc.hold(false);
        view.wait_for(group, failed, name);
        let mut names = WAITED.take();
        names.sort_unstable();
        names.dedup();
        if !names.is_empty() {
            waited.push(format!("{name}: {names:?}"));
        }
    }
    assert!(
        waited.is_empty(),
        "the window waits:\n{}",
        waited.join("\n")
    );
}

/// A bot whose first page did not come may be in use for long: nothing offers to start it.
#[test]
fn a_bot_that_did_not_load_is_not_a_new_one() {
    let (_runtime, _rpc, mut view, _) = forum();
    let bot = PeerId::from_user(301);
    view.live.write_session(|s| {
        let user = s.user_mut(tg_data::UserId(301)).expect("the user");
        user.bot_info = Some(Default::default());
    });
    // Nothing was queued: every request is refused.
    view.widget.open_section(HistorySectionKind::Main(bot));
    view.wait_for(bot, "could not be loaded", "bot");
    let _ = view.frame(bot);
    assert!(view.widget.inner().first_page_missing());
    assert!(!view.widget.is_bot_start_shown());
}
