//! Times such as `1:23` in the text under a video, a song or a voice message, as links to that
//! moment of it.
//!
//! Port origin: `AddTimestampLinks` and `TimeFromMatch` (`history_view_media.cpp`). tdesktop finds
//! them with
//! `(?<![^\s\(\)\[\]"\,\.\-])(?:(?:(\d{1,2}):)?(\d))?(\d):(\d\d)(?![^\s\(\)\[\]",\.\-\+])`.

use std::ops::Range;

use crate::{EntityInText, EntityType, TextWithEntities};

fn may_stand_before(c: char) -> bool {
    c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | '"' | ',' | '.' | '-')
}

fn may_stand_after(c: char) -> bool {
    may_stand_before(c) || c == '+'
}

/// `1:23`, `12:34`, `1:02:03` or `01:02:03` in seconds.
#[must_use]
pub fn timestamp_seconds(time: &str) -> Option<u32> {
    let number = |digits: &str| {
        digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse::<u32>().ok())
            .flatten()
    };
    let parts: Vec<&str> = time.split(':').collect();
    let (hours, minutes, seconds) = match parts[..] {
        [minutes, seconds] if matches!(minutes.len(), 1 | 2) => (None, minutes, seconds),
        [hours, minutes, seconds] if matches!(hours.len(), 1 | 2) && minutes.len() == 2 => {
            (Some(number(hours)?), minutes, seconds)
        }
        _ => return None,
    };
    if seconds.len() != 2 {
        return None;
    }
    let (minutes, seconds) = (number(minutes)?, number(seconds)?);
    (seconds < 60 && (hours.is_none() || minutes < 60))
        .then(|| hours.unwrap_or(0) * 3600 + minutes * 60 + seconds)
}

/// The times written in `text`: their bytes and the seconds they mean.
fn find(text: &str) -> Vec<(Range<usize>, u32)> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let part = |b: u8| b.is_ascii_digit() || b == b':';
    let mut at = 0;
    while let Some(start) = bytes[at..].iter().position(|b| part(*b)).map(|i| at + i) {
        let end = bytes[start..]
            .iter()
            .position(|b| !part(*b))
            .map_or(bytes.len(), |i| start + i);
        at = end;
        let free = text[..start]
            .chars()
            .next_back()
            .is_none_or(may_stand_before)
            && text[end..].chars().next().is_none_or(may_stand_after);
        if free && let Some(seconds) = timestamp_seconds(&text[start..end]) {
            found.push((start..end, seconds));
        }
    }
    found
}

/// `text` with every time up to `last_second` made a [`EntityType::MediaTimestamp`] whose data is
/// `link(seconds)`; `None` when there is none. A time inside another entity stays what it is,
/// except in a spoiler or a quote.
#[must_use]
pub fn add_timestamp_links(
    text: &TextWithEntities,
    last_second: u32,
    link: impl Fn(u32) -> String,
) -> Option<TextWithEntities> {
    if !text.text.contains(':') {
        return None;
    }
    let mut added = Vec::new();
    // UTF-16 length of the text up to `counted` bytes.
    let (mut counted, mut utf16) = (0, 0);
    for (bytes, seconds) in find(&text.text) {
        if seconds > last_second {
            continue;
        }
        utf16 += text.text[counted..bytes.start].encode_utf16().count();
        counted = bytes.start;
        let (from, till) = (utf16 as i32, (utf16 + bytes.len()) as i32);
        let taken = text.entities.iter().any(|e| {
            !matches!(
                e.entity_type(),
                EntityType::Spoiler | EntityType::Blockquote
            ) && e.offset() < till
                && e.offset() + e.length() > from
        });
        if !taken {
            added.push(EntityInText::with_data(
                EntityType::MediaTimestamp,
                from,
                till - from,
                link(seconds),
            ));
        }
    }
    if added.is_empty() {
        return None;
    }
    let mut result = text.clone();
    result.entities.extend(added);
    result.entities.sort_by_key(EntityInText::offset);
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(text: &str, last: u32) -> Vec<(String, String)> {
        let source = TextWithEntities::simple(text);
        let units: Vec<u16> = text.encode_utf16().collect();
        add_timestamp_links(&source, last, |s| s.to_string())
            .map_or_else(Vec::new, |linked| linked.entities)
            .iter()
            .map(|e: &EntityInText| {
                let (from, len) = (e.offset() as usize, e.length() as usize);
                let slice = String::from_utf16(&units[from..from + len]).expect("whole characters");
                (slice, e.data().to_owned())
            })
            .collect()
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        let own = |s: &str| s.to_owned();
        expected.iter().map(|(a, b)| (own(a), own(b))).collect()
    }

    #[test]
    fn times_up_to_the_end_are_links() {
        assert_eq!(
            times("0:00 start, (1:23) chorus 😀 12:34-13:00+ 1:02:03.", 4000),
            pairs(&[
                ("0:00", "0"),
                ("1:23", "83"),
                ("12:34", "754"),
                ("13:00", "780"),
                ("1:02:03", "3723"),
            ])
        );
        assert_eq!(
            times("0:59 1:00 1:01", 60),
            pairs(&[("0:59", "59"), ("1:00", "60")])
        );
    }

    #[test]
    fn what_only_looks_like_a_time_is_none() {
        for text in [
            "1:2", "1:234", "a1:23", "1:23a", "/1:23", "1:60", "1:60:00", "1:2:33", "123:45",
            "1:2:3:4", ":23", "1:", "1:23:", "no time", "",
        ] {
            assert_eq!(times(text, u32::MAX), pairs(&[]), "{text}");
        }
    }

    #[test]
    fn a_time_inside_another_link_stays_that_link() {
        let mut source = TextWithEntities::simple("1:23 2:34");
        source.entities.push(EntityInText::with_data(
            EntityType::CustomUrl,
            0,
            4,
            "https://a.example",
        ));
        source
            .entities
            .push(EntityInText::new(EntityType::Spoiler, 5, 4));
        let linked = add_timestamp_links(&source, 600, |s| s.to_string()).expect("one is free");
        let added: Vec<_> = linked
            .entities
            .iter()
            .filter(|e| e.entity_type() == EntityType::MediaTimestamp)
            .map(|e| (e.offset(), e.data().to_owned()))
            .collect();
        assert_eq!(added, [(5, "154".to_owned())]);
    }
}
