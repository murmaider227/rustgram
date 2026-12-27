//! Names and other foreign text inside a sentence: a right-to-left name or an invisible direction character in it
//! must not turn the words around it (`st::wrap_rtl`, `IsBidiControl` in `data/data_document.cpp`).

use std::borrow::Cow;

const FIRST_STRONG_ISOLATE: char = '\u{2068}';
const POP_DIRECTIONAL_ISOLATE: char = '\u{2069}';

/// An invisible character that changes the direction of the text around it (`IsBidiControl`).
#[must_use]
pub const fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// Letters and digits of the scripts written from right to left, by the blocks Unicode keeps for them.
const fn is_right_to_left(ch: char) -> bool {
    matches!(
        ch,
        '\u{0590}'..='\u{08FF}'
            | '\u{FB1D}'..='\u{FDFF}'
            | '\u{FE70}'..='\u{FEFC}'
            | '\u{10800}'..='\u{10FFF}'
            | '\u{1E800}'..='\u{1EFFF}'
    )
}

/// Whether `ch` can put the text around it into another order.
#[must_use]
pub const fn changes_direction(ch: char) -> bool {
    is_bidi_control(ch) || is_right_to_left(ch)
}

/// `text` for a place inside a sentence: whatever it holds, the sentence keeps its order (`st::wrap_rtl`).
///
/// Text without right-to-left letters and direction characters stays as it is. Other text goes between
/// FIRST STRONG ISOLATE and POP DIRECTIONAL ISOLATE. Isolates `text` itself opens are closed and a closing character
/// too many is left out, else it would end the isolate before the rest of `text`. A line break ends every isolate,
/// so each line gets its own.
#[must_use]
pub fn isolate(text: &str) -> Cow<'_, str> {
    if !text.chars().any(changes_direction) {
        return Cow::Borrowed(text);
    }
    let mut result = String::with_capacity(text.len() + 6);
    result.push(FIRST_STRONG_ISOLATE);
    let mut open = 1;
    for ch in text.chars() {
        match ch {
            '\u{2066}'..='\u{2068}' => open += 1,
            POP_DIRECTIONAL_ISOLATE if open == 1 => continue,
            POP_DIRECTIONAL_ISOLATE => open -= 1,
            // The paragraph separators of the bidirectional algorithm (class B).
            '\n' | '\r' | '\u{1C}'..='\u{1E}' | '\u{85}' | '\u{2029}' => {
                result.extend(std::iter::repeat_n(POP_DIRECTIONAL_ISOLATE, open));
                result.push(ch);
                result.push(FIRST_STRONG_ISOLATE);
                open = 1;
                continue;
            }
            _ => {}
        }
        result.push(ch);
    }
    result.extend(std::iter::repeat_n(POP_DIRECTIONAL_ISOLATE, open));
    Cow::Owned(result)
}

/// A file name a stranger gave: `photo\u{202E}gpj.exe` would look like `photoexe.jpg` (`DocumentData::setFileName`).
#[must_use]
pub fn file_name_without_bidi_controls(name: &str) -> String {
    name.replace(is_bidi_control, "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_names_stay_as_they_are() {
        for name in ["", "Alice", "Алиса", "C++", "日本 😀", "Line\nbreak"] {
            assert!(matches!(isolate(name), Cow::Borrowed(same) if same == name));
        }
    }

    #[test]
    fn a_name_cannot_reach_the_text_after_it() {
        assert_eq!(isolate("סם"), "\u{2068}סם\u{2069}");
        assert_eq!(isolate("a\u{202E}b"), "\u{2068}a\u{202E}b\u{2069}");
        // The name closes the isolate itself, or opens more than it closes.
        assert_eq!(isolate("a\u{2069}\u{202E}b"), "\u{2068}a\u{202E}b\u{2069}");
        assert_eq!(
            isolate("\u{2067}\u{2066}a"),
            "\u{2068}\u{2067}\u{2066}a\u{2069}\u{2069}\u{2069}"
        );
        assert_eq!(
            isolate("\u{2067}א\nb"),
            "\u{2068}\u{2067}א\u{2069}\u{2069}\n\u{2068}b\u{2069}"
        );
    }

    #[test]
    fn file_names_have_no_direction_characters() {
        assert_eq!(
            file_name_without_bidi_controls("photo\u{202E}gpj.exe"),
            "photo_gpj.exe"
        );
        assert_eq!(file_name_without_bidi_controls("שלום.txt"), "שלום.txt");
    }
}
