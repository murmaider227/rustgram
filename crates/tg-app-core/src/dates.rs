//! Dates and months in the language of the program, in local time (`lang/lang_keys.cpp`,
//! `ui/text/format_values.cpp`). Every date a person reads comes from here.
//!
//! A date of another year has its year (`langDateMaybeWithYear`), so each function asks what today
//! is. The ones with `_at` in their name are told; the others look at the clock.

use std::cell::Cell;

use tg_history::datetime::{LocalDateTime, format_time_short};
use tg_lang::{SimpleDate, keys, tr, with_current};

thread_local! {
    static TEST_NOW: Cell<Option<i64>> = const { Cell::new(None) };
}

/// Sets what [`now_unix`] says on this thread (`None`: the clock), for tests.
pub fn set_test_now(now: Option<i64>) {
    TEST_NOW.with(|cell| cell.set(now));
}

/// Takes the time format of the system, now and after each change of it (`QLocale::system()`);
/// `changed` is called from another thread then. Tests do not call this: they have
/// [`TimeFormat::default`](tg_history::time_format::TimeFormat).
pub fn follow_system_format(changed: impl Fn() + Send + 'static) {
    if let Some(format) = tg_platform::time_format::read() {
        take_system_format(format);
    }
    tg_platform::time_format::watch(move |format| {
        if take_system_format(format) {
            changed();
        }
    });
}

fn take_system_format(system: tg_platform::time_format::SystemTimeFormat) -> bool {
    let format = tg_history::time_format::TimeFormat {
        time: system.time,
        date: system.date,
        am: system.am,
        pm: system.pm,
        months: system.months,
    };
    format.is_usable() && tg_history::time_format::set(format)
}

/// The time of day `hour`:`minute`.
#[must_use]
pub fn time_of_day(hour: u32, minute: u32) -> String {
    let of = |value: u32| u8::try_from(value).unwrap_or(0);
    format_time_short(LocalDateTime::new(2026, 1, 1, of(hour), of(minute), 0))
}

/// The time now, in seconds since 1970.
#[must_use]
pub fn now_unix() -> i64 {
    TEST_NOW.with(Cell::get).unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs().cast_signed())
    })
}

fn local(at: impl Into<i64>) -> LocalDateTime {
    LocalDateTime::from_unix_local(at.into())
}

const fn simple(at: LocalDateTime) -> SimpleDate {
    SimpleDate {
        year: at.date.year,
        month: at.date.month,
        day: at.date.day,
    }
}

/// The local date of `at`.
#[must_use]
pub fn local_date(at: impl Into<i64>) -> SimpleDate {
    simple(local(at))
}

/// Seconds from `now` to the next local midnight.
#[must_use]
pub fn secs_to_midnight(now: impl Into<i64>) -> i64 {
    to_midnight(now.into(), |at| {
        tg_history::datetime::local_utc_offset_secs(at).into()
    })
}

/// A day on which the clocks change has 23 or 25 hours.
fn to_midnight(now: i64, offset: impl Fn(i64) -> i64) -> i64 {
    let by_clock = 86_400 - (now + offset(now)).rem_euclid(86_400);
    let changed = offset(now + by_clock) - offset(now);
    (by_clock - changed).max(1)
}

/// `QLocale::toString(date, QLocale::ShortFormat)` as the system writes it: `"20.11.26"`.
#[must_use]
pub fn short_date(at: LocalDateTime) -> String {
    tg_history::datetime::format_date_short(at)
}

/// `langDayOfMonth`: `"Nov 20"`, `"Nov 20, 2025"`.
#[must_use]
pub fn day_of_month_at(at: impl Into<i64>, now: impl Into<i64>) -> String {
    with_current(|lang| keys::day_of_month(lang, local_date(at), local_date(now)))
}

/// [`day_of_month_at`] now.
#[must_use]
pub fn day_of_month(at: impl Into<i64>) -> String {
    day_of_month_at(at, now_unix())
}

/// `langDayOfMonthFull`: `"November 20"`, `"November 20, 2025"`.
#[must_use]
pub fn day_of_month_full_at(at: impl Into<i64>, now: impl Into<i64>) -> String {
    with_current(|lang| keys::day_of_month_full(lang, local_date(at), local_date(now)))
}

/// [`day_of_month_full_at`] now.
#[must_use]
pub fn day_of_month_full(at: impl Into<i64>) -> String {
    day_of_month_full_at(at, now_unix())
}

/// `langDayOfMonthFull` of the day `days` before today.
#[must_use]
pub fn days_ago(days: u32) -> String {
    let now = now_unix();
    // From noon to noon: no change of the clocks moves it to another day.
    let noon = now + secs_to_midnight(now) - 43_200;
    day_of_month_full_at(noon - i64::from(days) * 86_400, now)
}

/// `langDayOfMonthShort`: `"Nov 20"`, and with a year `"20.11.25"`.
#[must_use]
pub fn day_of_month_short_at(at: impl Into<i64>, now: impl Into<i64>) -> String {
    let (at, now) = (local(at), local(now));
    let with_year = with_current(|lang| {
        keys::day_of_month(lang, simple(at), simple(now))
            != keys::day_of_month(lang, simple(at), simple(at))
    });
    if with_year {
        short_date(at)
    } else {
        with_current(|lang| keys::day_of_month(lang, simple(at), simple(at)))
    }
}

fn with_time(date: &str, at: LocalDateTime) -> String {
    tr::lng_mediaview_date_time(date, &format_time_short(at))
}

/// `langDateTime`: `"Nov 20 at 9:05"`.
#[must_use]
pub fn date_time_at(at: impl Into<i64>, now: impl Into<i64>) -> String {
    let at = at.into();
    with_time(&day_of_month_at(at, now), local(at))
}

/// [`date_time_at`] now.
#[must_use]
pub fn date_time(at: impl Into<i64>) -> String {
    date_time_at(at, now_unix())
}

/// `langDateTimeFull`: `"November 20 at 9:05"`.
#[must_use]
pub fn date_time_full_at(at: impl Into<i64>, now: impl Into<i64>) -> String {
    let at = at.into();
    with_time(&day_of_month_full_at(at, now), local(at))
}

/// [`date_time_full_at`] now.
#[must_use]
pub fn date_time_full(at: impl Into<i64>) -> String {
    date_time_full_at(at, now_unix())
}

/// "today at 9:05" or "yesterday at 9:05"; `None` for another day.
fn near_day(at: LocalDateTime, now: LocalDateTime) -> Option<String> {
    let time = format_time_short(at);
    match at.date.days_to(now.date) {
        0 => Some(tr::lng_mediaview_today(&time)),
        1 => Some(tr::lng_mediaview_yesterday(&time)),
        _ => None,
    }
}

/// `Ui::FormatDateTime`: `"today at 9:05"`, `"yesterday at 9:05"`, `"20.11.26 at 9:05"`.
#[must_use]
pub fn near_date_time_at(at: impl Into<i64>, now: impl Into<i64>) -> String {
    let at = local(at);
    near_day(at, local(now)).unwrap_or_else(|| with_time(&short_date(at), at))
}

/// [`near_date_time_at`] now.
#[must_use]
pub fn near_date_time(at: impl Into<i64>) -> String {
    near_date_time_at(at, now_unix())
}

/// `Api::FormatReadDate`: `"today at 9:05"`, `"yesterday at 9:05"`, `"Nov 20 at 9:05"`.
#[must_use]
pub fn read_date_at(at: impl Into<i64>, now: impl Into<i64>) -> String {
    let (at, now) = (at.into(), now.into());
    near_day(local(at), local(now))
        .unwrap_or_else(|| with_time(&day_of_month_short_at(at, now), local(at)))
}

/// `langMonthFull`: `"November"`, `"November 2025"`.
#[must_use]
pub fn month_heading(at: impl Into<i64>) -> String {
    with_current(|lang| keys::month_full(lang, local_date(at), local_date(now_unix())))
}

/// `langMonthOfYearFull`: `"November 2026"`.
#[must_use]
pub fn month_of_year(year: i32, month: u32) -> String {
    with_current(|lang| keys::month_of_year_full(lang, month_index(month), year))
}

/// The year it is now, where the program runs.
#[must_use]
pub fn this_year() -> i32 {
    local_date(now_unix()).year
}

fn month_index(month: u32) -> u8 {
    u8::try_from(month).unwrap_or(0)
}

/// `Lang::Month`: the month alone, `"November"`.
#[must_use]
pub fn month_name(month: u32) -> String {
    keys::month(month_index(month)).map_or_else(String::new, |name| with_current(|l| name.get(l)))
}

/// A day with its month, and with `year` when there is one: `Data::BirthdayText`, and `DayString` of
/// the box that chooses a date. `full` writes the month out.
#[must_use]
pub fn day_text(day: u32, month: u32, year: Option<i32>, full: bool) -> String {
    let name = if full {
        keys::month_day(month_index(month))
    } else {
        keys::month_small(month_index(month))
    };
    let Some(month) = name.map(|name| with_current(|lang| name.get(lang))) else {
        return String::new();
    };
    match year {
        Some(year) => tr::lng_month_day_year(&month, &day.to_string(), &year.to_string()),
        None => tr::lng_month_day(&month, &day.to_string()),
    }
}

/// The seven short names over a calendar, from Monday (`langDayOfWeek`).
#[must_use]
pub fn week_days() -> [String; 7] {
    with_current(|lang| std::array::from_fn(|i| keys::day_of_week(lang, i as u8 + 1)))
}

fn stats_day_month(at: i64) -> String {
    let at = local_date(at);
    let month = small_month(at);
    tr::lng_stats_day_month(&at.day.to_string(), &month)
}

fn small_month(at: SimpleDate) -> String {
    keys::month_small(at.month).map_or_else(String::new, |name| with_current(|l| name.get(l)))
}

fn stats_day_month_year(at: i64) -> String {
    let at = local_date(at);
    let month = small_month(at);
    tr::lng_stats_day_month_year(&at.day.to_string(), &month, &at.year.to_string())
}

/// `Statistic::LangDetailedDayMonth`: with the time, unless the moment is a midnight in UTC, which
/// stands for a whole day.
fn stats_detailed(at: i64) -> String {
    let time = local(at);
    let date = simple(time);
    let whole_day = at.rem_euclid(86_400) < 60;
    if !whole_day && at < 86_400 {
        return format_time_short(time);
    }
    let day = date.day.to_string();
    let week_day = with_current(|lang| keys::day_of_week(lang, time.date.weekday() as u8));
    let month = small_month(date);
    if whole_day {
        tr::lng_stats_weekday_day_month_year(&week_day, &day, &month, &date.year.to_string())
    } else {
        tr::lng_stats_weekday_day_month_time(&week_day, &day, &month, &format_time_short(time))
    }
}

fn stats_time(at: i64) -> String {
    format_time_short(local(at))
}

/// Gives the language and the time zone of the program to the crates that know neither: the charts
/// and the Instant View pages.
pub fn install() {
    tg_stats::format::set_date_texts(tg_stats::format::DateTexts {
        day_month: stats_day_month,
        day_month_year: stats_day_month_year,
        detailed: stats_detailed,
        time: stats_time,
    });
    tg_iv::prepare::set_date_text(date_time_full);
}

#[cfg(test)]
#[path = "dates_tests.rs"]
mod tests;
