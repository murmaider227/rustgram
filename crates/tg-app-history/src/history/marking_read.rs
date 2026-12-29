//! When the open chat may send read receipts (`messages.readHistory`, `readMessageContents`).
//!
//! Port origin:
//! - `Telegram/SourceFiles/mainwindow.cpp:604-614` (`MainWindow::markingAsRead`): the main widget is
//!   shown with no layer over it, the window is exposed, not minimized and active, and the user is
//!   not idle (`Api::Updates::isIdle`, `offlineIdleTimeout` without input).
//! - `Telegram/SourceFiles/history/history_widget.cpp:5051-5059` (`markingContentsRead`).
//! - `Telegram/SourceFiles/history/history_inner_widget.cpp:1489-1557` (`readTill` is the last shown
//!   unread incoming item; broadcasts need 4/5 of the item's height in view).

use std::time::Duration;

use tg_app_core::core_types::screen_lock::is_screen_locked;

/// `offlineIdleTimeout` default (`help.getConfig`, 30 s, same as
/// `tg_api::DEFAULT_OFFLINE_IDLE_TIMEOUT_MS`): after this long without input the user counts as
/// idle and nothing is marked read.
pub const OFFLINE_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Window state that decides whether shown messages may be marked read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WindowReadState {
    /// The OS window has keyboard focus (`isActive`).
    pub focused: bool,
    /// The OS window is minimized.
    pub minimized: bool,
    /// A box, layer, menu, the media viewer or another overlay covers the chat (`_layer`).
    pub covered: bool,
    /// The screen of the system is locked.
    pub screen_locked: bool,
    /// Time since the last user input anywhere in the OS, when known.
    pub idle: Option<Duration>,
}

/// `MainWindow::markingAsRead`: `true` only when the user can see the chat and is present.
#[must_use]
pub fn marking_as_read(state: WindowReadState) -> bool {
    state.focused
        && !state.minimized
        && !state.covered
        && !state.screen_locked
        && state.idle.is_none_or(|idle| idle < OFFLINE_IDLE_TIMEOUT)
}

/// [`marking_as_read`] for the current egui window. `covered` is computed by the caller that knows
/// the boxes, layers and overlays drawn over the chat.
///
/// Idle time is measured like `Core::Application::lastNonIdleTime`: from the later of the last OS
/// input (`tg_platform::system_info::idle_time`) and the app's own last activity (first frame,
/// any input event in this window, a focus change).
#[must_use]
pub fn window_marking_as_read(ctx: &egui::Context, covered: bool) -> bool {
    let (focused, minimized, active) = ctx.input(|i| {
        let active = !i.events.is_empty()
            || i.pointer.delta() != egui::Vec2::ZERO
            || i.smooth_scroll_delta != egui::Vec2::ZERO
            || !i.keys_down.is_empty();
        (i.focused, i.viewport().minimized == Some(true), active)
    });
    let app_idle = app_idle_time(ctx, active);
    let idle = tg_platform::system_info::idle_time().map_or(app_idle, |os| os.min(app_idle));
    marking_as_read(WindowReadState {
        focused,
        minimized,
        covered,
        screen_locked: is_screen_locked(ctx),
        idle: Some(idle),
    })
}

/// Time since the app's own last activity, kept in the egui context (`updateNonIdle`).
fn app_idle_time(ctx: &egui::Context, active: bool) -> Duration {
    // Of each window: with two of them the focus would change all the time.
    let id = egui::Id::unique("tg_history_last_non_idle").with(ctx.viewport_id());
    let now = std::time::Instant::now();
    let focused = ctx.input(|i| i.focused);
    let last = ctx.data_mut(|d| {
        let entry = d.get_temp::<(std::time::Instant, bool)>(id);
        let focus_changed = entry.is_some_and(|(_, was_focused)| was_focused != focused);
        let last = match entry {
            Some((last, _)) if !active && !focus_changed => last,
            _ => now,
        };
        d.insert_temp(id, (last, focused));
        last
    });
    now.saturating_duration_since(last)
}

/// `unreadShown` (`history_inner_widget.cpp:1531-1536`): whether an unread item spanning
/// `[top, bottom)` counts as seen in the visible range `[vis_top, vis_bottom)`. Broadcast posts
/// need the point at 4/5 of their height in view, other chats any overlap.
#[must_use]
pub const fn unread_item_shown(
    broadcast: bool,
    top: i32,
    bottom: i32,
    vis_top: i32,
    vis_bottom: i32,
) -> bool {
    if broadcast {
        let y = top + (bottom - top) * 4 / 5;
        vis_bottom >= y && vis_top <= y
    } else {
        vis_bottom > top && vis_top < bottom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The main window has not the focus while a separate one has it: that is no activity.
    #[test]
    fn two_windows_do_not_keep_each_other_awake() {
        let ctx = egui::Context::default();
        let away = Duration::from_millis(60);
        let mut idle = Duration::ZERO;
        for _ in 0..2 {
            let input = egui::RawInput {
                focused: true,
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                idle = app_idle_time(ui.ctx(), false);
            });
            out.textures_delta.clear();
            let chat = egui::ViewportId::from_hash_of("chat");
            let other = egui::RawInput {
                viewport_id: chat,
                viewports: std::iter::once((chat, egui::ViewportInfo::default())).collect(),
                focused: false,
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(other, |ui| {
                let _ = app_idle_time(ui.ctx(), false);
            });
            out.textures_delta.clear();
            std::thread::sleep(away);
        }
        assert!(idle >= away, "{idle:?}");
    }

    fn present() -> WindowReadState {
        WindowReadState {
            focused: true,
            minimized: false,
            covered: false,
            screen_locked: false,
            idle: Some(Duration::from_secs(1)),
        }
    }

    #[test]
    fn a2_marking_as_read_requires_a_present_user_and_an_uncovered_chat() {
        assert!(marking_as_read(present()));
        assert!(marking_as_read(WindowReadState {
            idle: None,
            ..present()
        }));
        assert!(!marking_as_read(WindowReadState {
            focused: false,
            ..present()
        }));
        assert!(!marking_as_read(WindowReadState {
            minimized: true,
            ..present()
        }));
        assert!(!marking_as_read(WindowReadState {
            covered: true,
            ..present()
        }));
        assert!(!marking_as_read(WindowReadState {
            screen_locked: true,
            ..present()
        }));
        assert!(!marking_as_read(WindowReadState {
            idle: Some(OFFLINE_IDLE_TIMEOUT),
            ..present()
        }));
        assert!(!marking_as_read(WindowReadState {
            idle: Some(Duration::from_secs(70)),
            ..present()
        }));
    }

    /// The window keeps its focus behind the lock screen, and nobody has been away for long yet.
    #[test]
    fn nothing_is_read_behind_the_lock_screen() {
        use tg_app_core::core_types::screen_lock::set_screen_locked;
        let ctx = egui::Context::default();
        let marks = || {
            let input = egui::RawInput {
                focused: true,
                ..egui::RawInput::default()
            };
            let mut marks = false;
            let mut out = ctx.run_ui(input, |ui| marks = window_marking_as_read(ui.ctx(), false));
            out.textures_delta.clear();
            marks
        };
        assert!(marks());
        set_screen_locked(&ctx, true);
        assert!(!marks());
        set_screen_locked(&ctx, false);
        assert!(marks());
    }

    #[test]
    fn a2_app_activity_counts_as_non_idle() {
        let ctx = egui::Context::default();
        assert!(
            app_idle_time(&ctx, false) < Duration::from_secs(1),
            "first frame is active"
        );
        // Of each window: with two of them the focus would change all the time.
        let id = egui::Id::unique("tg_history_last_non_idle").with(ctx.viewport_id());
        let long_ago = std::time::Instant::now()
            .checked_sub(Duration::from_secs(120))
            .expect("clock");
        let focused = ctx.input(|i| i.focused);
        ctx.data_mut(|d| d.insert_temp(id, (long_ago, focused)));
        assert!(
            app_idle_time(&ctx, false) >= OFFLINE_IDLE_TIMEOUT,
            "no input: idle"
        );
        assert!(
            app_idle_time(&ctx, true) < Duration::from_secs(1),
            "input: active again"
        );
    }

    #[test]
    fn offline_idle_timeout_matches_the_api_default() {
        assert_eq!(
            OFFLINE_IDLE_TIMEOUT,
            Duration::from_millis(tg_api::DEFAULT_OFFLINE_IDLE_TIMEOUT_MS)
        );
    }

    /// Views count for posts that are on screen, for a person who looks, and once
    /// (`HistoryInner::paintEvent`, `scheduleIncrement`).
    #[test]
    fn only_posts_on_screen_are_counted_and_only_while_somebody_looks() {
        use crate::history::tests_w4_text_snap::{group_peer, inner_harness, message};
        use tg_app_core::stand_in::types::MsgId;

        let peer = group_peer();
        let text = "A post with some lines.\n".repeat(6);
        let messages = (1..=12).map(|id| {
            let mut post = message(peer, id, 1003, "News", &text);
            // The fourth from the end is no post of a channel.
            post.views = (id != 9).then_some(5);
            post
        });
        let size = egui::Vec2::new(420.0, 460.0);
        let mut view = inner_harness(messages.collect(), size);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        view.event(egui::Event::PointerMoved(rect.center()));
        let wheel = |up: f32| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Unknown,
            delta: egui::Vec2::new(0.0, up),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        };
        view.run_steps(4);
        let counted = view.state().store.ext.counted_views.clone();
        let [.., (of, ids)] = counted.as_slice() else {
            panic!("the posts on screen count");
        };
        assert_eq!(*of, peer);
        // The list is at its end; the first posts were never seen.
        assert!(ids.contains(&MsgId(12)) && !ids.contains(&MsgId(1)));
        assert!(!ids.contains(&MsgId(9)) && ids.len() < 6, "{ids:?}");
        view.run_steps(6);
        let now = &view.state().store.ext.counted_views;
        assert_eq!(*now, counted, "the same posts are not told again");

        // The window is behind another one, or a box covers the chat: other posts come on screen
        // and nobody sees them.
        view.state_mut().inner.set_marking_as_read(false);
        view.event(wheel(600.0));
        view.run_steps(20);
        assert_eq!(view.state().store.ext.counted_views, counted);
        view.state_mut().inner.set_marking_as_read(true);
        view.state_mut().inner.set_host_overlay_open(true);
        view.run_steps(4);
        assert_eq!(view.state().store.ext.counted_views, counted);

        view.state_mut().inner.set_host_overlay_open(false);
        view.run_steps(4);
        let now = &view.state().store.ext.counted_views;
        let (_, ids) = now.last().expect("counted");
        assert!(now.len() > counted.len() && !ids.contains(&MsgId(12)));
    }

    #[test]
    fn a3_broadcast_posts_need_four_fifths_in_view() {
        // 100 px post at [0, 100): the 4/5 point is y = 80.
        assert!(unread_item_shown(true, 0, 100, 0, 80));
        assert!(!unread_item_shown(true, 0, 100, 0, 79));
        assert!(!unread_item_shown(true, 0, 100, 81, 400));
        // Any overlap is enough outside broadcasts.
        assert!(unread_item_shown(false, 0, 100, 99, 400));
        assert!(!unread_item_shown(false, 0, 100, 100, 400));
        assert!(!unread_item_shown(false, 200, 300, 0, 200));
    }
}
