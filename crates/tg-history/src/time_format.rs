//! How times and short dates are written (`QLocale::toString(…, QLocale::ShortFormat)`).
//!
//! The one place all of the interface goes through. The program sets here what the system says when
//! it starts and when that changes; until then, and in tests, it is [`TimeFormat::default`].

use std::cell::RefCell;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use crate::datetime::LocalDateTime;

/// The short formats of a system, written as Windows writes them: `h`, `hh`, `H`, `HH`, `m`, `mm`,
/// `s`, `ss`, `t`, `tt`, `d`, `dd`, `M`, `MM`, `MMM`, `MMMM`, `yy`, `yyyy`, and text in quotes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeFormat {
    /// The time: `"h:mm tt"`.
    pub time: String,
    /// The date: `"M/d/yy"`.
    pub date: String,
    /// What `tt` is before noon.
    pub am: String,
    /// What `tt` is after noon.
    pub pm: String,
    /// The short names of the months, for a date with `MMM`; numbers where there is none.
    pub months: Vec<String>,
}

impl Default for TimeFormat {
    /// 24 hours and `"20.11.26"`.
    fn default() -> Self {
        Self::new("H:mm", "dd.MM.yy")
    }
}

impl TimeFormat {
    /// The formats `time` and `date` with "AM" and "PM".
    #[must_use]
    pub fn new(time: &str, date: &str) -> Self {
        Self {
            time: time.to_owned(),
            date: date.to_owned(),
            am: "AM".to_owned(),
            pm: "PM".to_owned(),
            months: Vec::new(),
        }
    }

    /// Whether both say something: a system can leave them empty.
    #[must_use]
    pub fn is_usable(&self) -> bool {
        let has = |format: &str, letters: [char; 2]| letters.iter().all(|c| format.contains(*c));
        (has(&self.time, ['h', 'm']) || has(&self.time, ['H', 'm'])) && has(&self.date, ['d', 'M'])
    }

    /// The time of `at`.
    #[must_use]
    pub fn time(&self, at: LocalDateTime) -> String {
        self.write(&self.time, at)
    }

    /// The date of `at`.
    #[must_use]
    pub fn date(&self, at: LocalDateTime) -> String {
        self.write(&self.date, at)
    }

    fn write(&self, format: &str, at: LocalDateTime) -> String {
        let mut out = String::with_capacity(format.len() + 4);
        let mut chars = format.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\'' {
                // Two of them are one that is written, in a quoted text too.
                if chars.next_if_eq(&'\'').is_some() {
                    out.push('\'');
                    continue;
                }
                while let Some(quoted) = chars.next() {
                    if quoted == '\'' && chars.next_if_eq(&'\'').is_none() {
                        break;
                    }
                    out.push(quoted);
                }
                continue;
            }
            if !"hHmstdMy".contains(c) {
                out.push(c);
                continue;
            }
            let mut count = 1;
            while chars.next_if_eq(&c).is_some() {
                count += 1;
            }
            let half = if at.hour < 12 { &self.am } else { &self.pm };
            let number = match c {
                'H' => at.hour.into(),
                'h' => (u32::from(at.hour) + 11) % 12 + 1,
                'm' => at.minute.into(),
                's' => at.second.into(),
                'd' => at.date.day.into(),
                'M' => at.date.month.into(),
                'y' if count > 2 => at.date.year.unsigned_abs(),
                'y' => at.date.year.rem_euclid(100).unsigned_abs(),
                _ => {
                    out.extend(half.chars().take(if count == 1 { 1 } else { usize::MAX }));
                    continue;
                }
            };
            let month = usize::from(at.date.month).checked_sub(1);
            if c == 'M'
                && count > 2
                && let Some(name) = month.and_then(|month| self.months.get(month))
            {
                out.push_str(name);
                continue;
            }
            // Writing to a string does not fail.
            let _ = write!(out, "{number:0width$}", width = count.min(2));
        }
        out.trim().to_owned()
    }
}

static CURRENT: LazyLock<RwLock<Arc<TimeFormat>>> = LazyLock::new(RwLock::default);
static GENERATION: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static TEST_FORMAT: RefCell<Option<(u64, Arc<TimeFormat>)>> = const { RefCell::new(None) };
}

/// The formats of now.
#[must_use]
pub fn current() -> Arc<TimeFormat> {
    if let Some(format) = TEST_FORMAT.with_borrow(|test| test.as_ref().map(|t| Arc::clone(&t.1))) {
        return format;
    }
    Arc::clone(&CURRENT.read().unwrap_or_else(PoisonError::into_inner))
}

/// Another number after the formats changed, for what keeps texts or their widths.
#[must_use]
pub fn generation() -> u64 {
    TEST_FORMAT
        .with_borrow(|test| test.as_ref().map(|t| t.0))
        .unwrap_or_else(|| GENERATION.load(Ordering::Acquire))
}

/// Sets the formats for the whole program; `false` when they are the same as before.
pub fn set(format: TimeFormat) -> bool {
    let mut current = CURRENT.write().unwrap_or_else(PoisonError::into_inner);
    if **current == format {
        return false;
    }
    *current = Arc::new(format);
    GENERATION.fetch_add(1, Ordering::AcqRel);
    true
}

/// Sets the formats for this thread only (`None`: those of the program), for tests.
pub fn set_for_test(format: Option<TimeFormat>) {
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    TEST_FORMAT.set(format.map(|format| (generation, Arc::new(format))));
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENING: LocalDateTime = LocalDateTime::new(2026, 11, 5, 21, 5, 7);

    fn written(time: &str, date: &str, at: LocalDateTime) -> (String, String) {
        let format = TimeFormat::new(time, date);
        assert!(format.is_usable(), "{format:?}");
        (format.time(at), format.date(at))
    }

    fn pair(time: &str, date: &str) -> (String, String) {
        (time.to_owned(), date.to_owned())
    }

    #[test]
    fn formats_of_systems() {
        let same = |time, date, expected_time, expected_date| {
            let expected = pair(expected_time, expected_date);
            assert_eq!(written(time, date, EVENING), expected);
        };
        same("H:mm", "dd.MM.yy", "21:05", "05.11.26");
        same("h:mm tt", "M/d/yyyy", "9:05 PM", "11/5/2026");
        same("hh:mm t", "yyyy-MM-dd", "09:05 P", "2026-11-05");
        same("HH' h 'mm", "d. M. yyyy", "21 h 05", "5. 11. 2026");
        same("H 'o''clock' mm", "yy/M/d", "21 o'clock 05", "26/11/5");
        let mut korean = TimeFormat::new("tt h:mm", "yy. M. d.");
        (korean.am, korean.pm) = ("오전".to_owned(), "오후".to_owned());
        assert_eq!(korean.time(EVENING), "오후 9:05");
        let mut names = TimeFormat::new("H:mm", "dd-MMM-yy");
        assert_eq!(names.date(EVENING), "05-11-26");
        names.months = (1..=12).map(|month| format!("m{month}")).collect();
        assert_eq!(names.date(EVENING), "05-m11-26");
    }

    #[test]
    fn noon_and_midnight_are_twelve() {
        let at = |hour| {
            let at = LocalDateTime::new(2026, 1, 1, hour, 0, 0);
            TimeFormat::new("h:mm tt", "M/d/yy").time(at)
        };
        let said: Vec<_> = [0, 1, 11, 12, 13, 23].map(at).into();
        let expected = ["12:00 AM", "1:00 AM", "11:00 AM"];
        assert_eq!(said[..3], expected);
        assert_eq!(said[3..], ["12:00 PM", "1:00 PM", "11:00 PM"]);
    }

    #[test]
    fn a_system_that_says_nothing_is_not_used() {
        assert!(!TimeFormat::new("", "").is_usable());
        assert!(!TimeFormat::new("h:mm", "yyyy").is_usable());
        assert!(TimeFormat::default().is_usable());
    }

    #[test]
    fn a_format_for_a_test_is_for_its_thread() {
        let before = generation();
        set_for_test(Some(TimeFormat::new("h:mm tt", "M/d/yy")));
        assert_ne!(generation(), before);
        assert_eq!(current().time(EVENING), "9:05 PM");
        let other = std::thread::spawn(|| current().time(EVENING)).join();
        assert_eq!(other.expect("the other thread"), "21:05");
        set_for_test(None);
        assert_eq!(current().time(EVENING), "21:05");
    }
}
