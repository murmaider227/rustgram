//! Letters and keys in the order they were pressed.
//!
//! Qt hands every key to the widget that has the keyboard at that moment. egui gives a whole frame at
//! once, and shortcuts, Enter and clicks are looked at before the fields get the letters. When a
//! frame takes long, letters typed before such a key would go where the key leads, and those typed
//! after it into the message it sends. So a frame gets either letters or such a key; the rest of
//! what came in waits for the next one.

use egui::{Context, Event, ImeEvent, Key, Modifiers, RawInput, ViewportIdMap};

/// Keeps what is for later frames, for each window.
#[derive(Debug, Default)]
struct KeyOrder {
    waiting: ViewportIdMap<Vec<Event>>,
}

/// Turns the order of keys on for `ctx`; more calls do nothing.
pub fn install(ctx: &Context) {
    crate::over::install(ctx);
    ctx.add_plugin(KeyOrder::default());
}

/// Puts keys that nobody could take before all that waits for the next frame of this window.
pub(crate) fn give_back(ctx: &Context, mut keys: Vec<Event>) {
    if keys.is_empty() {
        return;
    }
    let order = ctx.plugin_or_default::<KeyOrder>();
    let mut order = order.lock();
    let waiting = order.waiting.entry(ctx.viewport_id()).or_default();
    keys.append(waiting);
    *waiting = keys;
}

impl egui::Plugin for KeyOrder {
    fn debug_name(&self) -> &'static str {
        "tg_key_order"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        let window = input.viewport_id;
        if let Some(mut waiting) = self.waiting.remove(&window) {
            waiting.append(&mut input.events);
            input.events = waiting;
        }
        let end = end_of_frame(&input.events);
        if end < input.events.len() {
            self.waiting.insert(window, input.events.split_off(end));
            ctx.request_repaint_of(window);
        }
    }
}

/// How many of `events` one frame can take.
fn end_of_frame(events: &[Event]) -> usize {
    let (mut typed, mut acted) = (false, false);
    for (index, event) in events.iter().enumerate() {
        let types = is_typing(event);
        let acts = is_action(event);
        // Alt with a key opens a chat before the fields are drawn: the letters after it are for that.
        let opens =
            matches!(event, Event::Key { modifiers, .. } if modifiers.alt && !modifiers.ctrl);
        // Which modifiers were down for a key is read from the state after the whole frame.
        let lets_go = matches!(event, Event::ModifiersChanged(_));
        // Each press of Escape is a step of its own, from what the key before it led to.
        let goes_back = matches!(
            event,
            Event::Key {
                key: Key::Escape,
                pressed: true,
                ..
            }
        );
        if (acted && (types || lets_go || goes_back)) || (typed && acts) {
            return index;
        }
        typed |= types;
        acted |= acts && !opens;
    }
    events.len()
}

fn is_typing(event: &Event) -> bool {
    match event {
        Event::Text(text) | Event::Paste(text) | Event::Ime(ImeEvent::Commit(text)) => {
            !text.is_empty()
        }
        Event::Ime(ImeEvent::Preedit { .. }) => true,
        _ => false,
    }
}

/// Whether the event can choose, send or open something, or give the keyboard to somebody else.
/// Keys that only move in a text or delete from it are taken by the field in their order.
fn is_action(event: &Event) -> bool {
    match event {
        Event::PointerButton { .. } => true,
        Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => {
            let Modifiers {
                alt, ctrl, command, ..
            } = *modifiers;
            alt || ctrl
                || command
                || matches!(
                    key,
                    Key::Enter
                        | Key::Tab
                        | Key::Escape
                        | Key::ArrowUp
                        | Key::ArrowDown
                        | Key::PageUp
                        | Key::PageDown
                )
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use egui::ViewportId;

    use super::*;

    fn text(text: &str) -> Event {
        Event::Text(text.to_owned())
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

    /// What `frames` frames get of `events` that all came before the first one.
    fn frames(events: Vec<Event>, frames: usize) -> Vec<Vec<Event>> {
        let ctx = Context::default();
        install(&ctx);
        let count = events.len();
        let mut input = RawInput {
            events,
            ..RawInput::default()
        };
        let mut seen = Vec::new();
        for _ in 0..frames {
            let mut out = ctx.run_ui(input.take(), |ui| {
                seen.push(ui.input(|i| i.events.clone()));
            });
            out.textures_delta.clear();
            let window = &out.viewport_output[&ViewportId::ROOT];
            let waits = seen.iter().map(Vec::len).sum::<usize>() < count;
            if waits {
                assert!(
                    window.repaint_delay.is_zero(),
                    "the next frame comes at once"
                );
            }
        }
        seen
    }

    #[test]
    fn letters_of_one_word_come_together() {
        let word = vec![
            key(Key::A, Modifiers::NONE),
            text("a"),
            key(Key::ArrowLeft, Modifiers::NONE),
            key(Key::Backspace, Modifiers::NONE),
            text("b"),
        ];
        assert_eq!(frames(word.clone(), 2), [word, vec![]]);
    }

    #[test]
    fn enter_and_shortcuts_part_the_letters_around_them() {
        let enter = key(Key::Enter, Modifiers::NONE);
        let next = key(Key::ArrowDown, Modifiers::ALT);
        let all = vec![text("a"), enter.clone(), text("b"), next.clone(), text("c")];
        let expected = [
            vec![text("a")],
            vec![enter],
            vec![text("b")],
            vec![next, text("c")],
            vec![],
        ];
        assert_eq!(frames(all, 5), expected);
    }

    #[test]
    fn a_modifier_let_go_in_the_same_frame_still_counts_for_its_key() {
        let shift = Event::ModifiersChanged(Modifiers::SHIFT);
        let none = Event::ModifiersChanged(Modifiers::NONE);
        let enter = key(Key::Enter, Modifiers::SHIFT);
        let all = vec![shift.clone(), enter.clone(), none.clone()];
        assert_eq!(frames(all, 2), [vec![shift, enter], vec![none]]);
    }
}
