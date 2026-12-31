//! Letters that come on the wrong key.
//!
//! For a letter outside the Latin alphabet egui adds the key at the same place of a Latin keyboard, so that
//! shortcuts work in every layout. Programs that type for a person (dictation, on-screen keyboards) put letters
//! on any key code, Enter and Backspace too: a message was sent in the middle of a word.

use egui::{Event, Key};

/// Keys that do something in a text field and never make a letter.
const fn acts(key: Key) -> bool {
    matches!(
        key,
        Key::Enter
            | Key::Backspace
            | Key::Delete
            | Key::Tab
            | Key::Escape
            | Key::Insert
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::ArrowLeft
            | Key::ArrowRight
            | Key::ArrowUp
            | Key::ArrowDown
    )
}

/// Drops the press of such a key when it made a letter: the letter follows it at once.
pub fn drop_keys_of_letters(events: &mut Vec<Event>) {
    let mut index = 0;
    while index + 1 < events.len() {
        let is_letter = matches!(
            (&events[index], &events[index + 1]),
            (Event::Key { key, pressed: true, .. }, Event::Text(text)) if acts(*key) && !text.is_empty()
        );
        if is_letter {
            events.remove(index);
        }
        index += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn a_letter_on_the_enter_key_is_only_a_letter() {
        let mut events = vec![
            press(Key::Enter),
            Event::Text("\u{457}".to_owned()),
            press(Key::Backspace),
            Event::Text("\u{434}".to_owned()),
        ];
        drop_keys_of_letters(&mut events);
        assert_eq!(
            events,
            [
                Event::Text("\u{457}".to_owned()),
                Event::Text("\u{434}".to_owned())
            ]
        );
    }

    #[test]
    fn real_keys_stay() {
        let typed = vec![
            press(Key::A),
            Event::Text("a".to_owned()),
            press(Key::Enter),
            press(Key::B),
            Event::Text("b".to_owned()),
            press(Key::Backspace),
        ];
        let mut events = typed.clone();
        drop_keys_of_letters(&mut events);
        assert_eq!(events, typed);
    }
}
