//! Version gate for the backend reads an open chat repeats on every frame.
//!
//! `peer_info`, the pinned bar and the own name were read on each frame and returned the same
//! values as the frame before. [`BackendReadGate`] lets the view keep the last result while
//! [`HistoryBackend::chat_version`](crate::history::backend::HistoryBackend::chat_version)
//! stays the same.
//!
//! The version only covers what the backend counts as a change, so the gate also re-reads:
//! - once per wall-clock second (`peer_info` carries clock-derived text such as "last seen",
//!   and a missed version bump can then never show old data for longer than that),
//! - on a frame with input and on the frame after it (an action the user just took is read
//!   back at once, as before, whatever the backend does with its version). A turn of the wheel
//!   and a pointer that moves with no button held change nothing in the chat, and would come on
//!   nearly every frame of a scroll.
//!
//! A backend that does not track changes returns a new version on every call, so its views
//! read on every frame exactly as they did without the gate.

use std::time::{SystemTime, UNIX_EPOCH};

use tg_app_core::stand_in::types::PeerId;

fn unix_second() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whether the user may have changed something in the chat this frame.
fn acted(input: &egui::InputState) -> bool {
    let held = input.pointer.any_down();
    input.events.iter().any(|event| match event {
        egui::Event::MouseWheel { .. } => false,
        egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_) => held,
        _ => true,
    })
}

/// Decides once per frame whether the gated reads must be repeated.
#[derive(Debug, Default)]
pub(crate) struct BackendReadGate {
    /// `(peer, chat version, wall-clock second)` of the last frame.
    last: Option<(PeerId, u64, u64)>,
    input_last_frame: bool,
    /// Moves whenever the reads must be repeated; a [`Gated`] value read at an older generation
    /// is stale.
    generation: u64,
}

impl BackendReadGate {
    /// Call once per frame with the chat's version, read before the data it guards. Returns the
    /// generation to pass to [`Gated::get_or_read`].
    pub(crate) fn begin_frame(&mut self, ctx: &egui::Context, peer: PeerId, version: u64) -> u64 {
        let input_now = ctx.input(acted);
        let key = (peer, version, unix_second());
        if self.last != Some(key) || input_now || self.input_last_frame {
            self.generation = self.generation.wrapping_add(1);
        }
        self.last = Some(key);
        self.input_last_frame = input_now;
        self.generation
    }
}

/// A backend read kept while the gate's generation stays the same.
#[derive(Debug)]
pub(crate) struct Gated<T> {
    generation: u64,
    value: T,
}

impl<T> Gated<T> {
    /// The kept value, whatever generation it was read at.
    pub(crate) const fn value(&self) -> &T {
        &self.value
    }

    /// The kept value if it was read at `generation`, otherwise the result of `read`.
    pub(crate) fn get_or_read(
        slot: &mut Option<Self>,
        generation: u64,
        read: impl FnOnce() -> T,
    ) -> &T {
        let gated = match slot.take() {
            Some(kept) if kept.generation == generation => kept,
            _ => Self {
                generation,
                value: read(),
            },
        };
        &slot.insert(gated).value
    }
}

#[cfg(test)]
mod tests {
    use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Vec2};

    use super::*;

    const CHAT: PeerId = PeerId(7);

    /// The generation after a frame with `events`; the second of the clock is taken out.
    fn frame(gate: &mut BackendReadGate, ctx: &Context, version: u64, events: Vec<Event>) -> u64 {
        let mut generation = 0;
        let input = RawInput {
            events,
            ..RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            if let Some((_, _, second)) = &mut gate.last {
                *second = unix_second();
            }
            generation = gate.begin_frame(ui.ctx(), CHAT, version);
        });
        output.textures_delta.clear();
        generation
    }

    fn wheel() -> Event {
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, -1.0),
            source: egui::MouseWheelSource::Wheel,
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        }
    }

    fn button(pressed: bool) -> Event {
        Event::PointerButton {
            pos: Pos2::new(5.0, 5.0),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn scrolling_and_hovering_read_nothing_again() {
        let (mut gate, ctx) = (BackendReadGate::default(), Context::default());
        let first = frame(&mut gate, &ctx, 1, Vec::new());
        for _ in 0..5 {
            assert_eq!(frame(&mut gate, &ctx, 1, vec![wheel()]), first);
            let moved = Event::PointerMoved(Pos2::new(3.0, 3.0));
            assert_eq!(frame(&mut gate, &ctx, 1, vec![moved]), first);
        }
        assert_ne!(
            frame(&mut gate, &ctx, 2, vec![wheel()]),
            first,
            "a new version"
        );
    }

    #[test]
    fn a_click_a_key_and_a_drag_are_read_back_on_their_frame_and_the_next() {
        let (mut gate, ctx) = (BackendReadGate::default(), Context::default());
        let mut last = frame(&mut gate, &ctx, 1, Vec::new());
        let mut read_again = |events: Vec<Event>| {
            let now = frame(&mut gate, &ctx, 1, events);
            std::mem::replace(&mut last, now) != now
        };
        assert!(read_again(vec![button(true)]));
        let dragged = Event::PointerMoved(Pos2::new(9.0, 9.0));
        assert!(read_again(vec![dragged]), "a drag with the button held");
        assert!(read_again(vec![button(false)]));
        assert!(read_again(Vec::new()), "the frame after the release");
        assert!(!read_again(Vec::new()));
        assert!(read_again(vec![Event::Text("a".to_owned())]));
        assert!(read_again(vec![wheel()]), "the frame after the letter");
        assert!(!read_again(vec![wheel()]));
    }
}
