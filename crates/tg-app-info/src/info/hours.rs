//! Business hours in a profile (`CreateWorkingHours`, `info/profile/info_profile_actions.cpp`):
//! open or closed now, when it opens, and the week, in the time of the reader or of the business.

use tg_app_core::business::model::{
    SECONDS_PER_DAY, SECONDS_PER_WEEK, WorkingInterval, WorkingIntervals, extract_day_intervals,
    is_full_open, replace_day_intervals,
};
use tg_app_core::info::own_profile::OwnHours;
use tg_lang::tr;

/// The hours at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoursNow {
    /// Whether it is open.
    pub is_open: bool,
    /// The hours of today, or when it opens.
    pub when: String,
    /// The hours of today.
    pub today: String,
    /// The six days after today: the name and the hours.
    pub week: Vec<(String, String)>,
    /// Whether the times differ between the reader and the business, so that one can switch.
    pub can_switch: bool,
}

/// `OpensIn`: seconds until it opens, `0` while it is open.
fn opens_in(intervals: &WorkingIntervals, now: i32) -> i32 {
    let mut closest = SECONDS_PER_WEEK;
    for interval in &intervals.list {
        if interval.start <= now && interval.end > now {
            return 0;
        } else if interval.start > now {
            closest = closest.min(interval.start - now);
        } else if interval.start < now {
            closest = closest.min(interval.start + SECONDS_PER_WEEK - now);
        }
    }
    closest
}

/// `FormatDayTime`.
fn day_time(time: i32) -> String {
    let wrap = |value: i32| format!("{:02}:{:02}", value / 3600, (value % 3600) / 60);
    if time > SECONDS_PER_DAY {
        tr::lng_info_hours_next_day(&wrap(time - SECONDS_PER_DAY))
    } else {
        wrap(if time == SECONDS_PER_DAY { 0 } else { time })
    }
}

/// `ShiftedIntervals`: the same week on a clock that is `delta` seconds ahead.
fn shifted(intervals: &WorkingIntervals, delta: i32) -> WorkingIntervals {
    let mut list: Vec<WorkingInterval> = intervals.list.clone();
    if delta == 0 || list.is_empty() {
        return WorkingIntervals { list };
    }
    for interval in &mut list {
        *interval = interval.shifted(delta);
    }
    while let Some(&first) = list.first()
        && first.start < 0
    {
        if first.end > 0 {
            list.push(WorkingInterval::new(
                first.start + SECONDS_PER_WEEK,
                SECONDS_PER_WEEK,
            ));
            list[0].start = 0;
        } else {
            list.push(first.shifted(SECONDS_PER_WEEK));
            list.remove(0);
        }
    }
    WorkingIntervals { list }.normalized()
}

/// The hours of each day by the clock of the reader. A day that is open all the time stays one.
fn by_my_days(hours: &WorkingIntervals, delta: i32) -> WorkingIntervals {
    let is_full = |day: i32| is_full_open(&extract_day_intervals(hours, day));
    let mut rest = hours.clone();
    for day in (0..7).filter(|day| is_full(*day)) {
        rest = replace_day_intervals(&rest, day, WorkingIntervals::default());
    }
    let mut result = shifted(&rest, delta);
    for day in (0..7).filter(|day| is_full(*day)) {
        let whole = WorkingIntervals {
            list: vec![WorkingInterval::new(0, SECONDS_PER_DAY)],
        };
        result = replace_day_intervals(&result, day, whole);
    }
    result
}

/// `FormatDayHours`.
fn day_hours(theirs: &WorkingIntervals, mine: &WorkingIntervals, my: bool, day: i32) -> String {
    let local = extract_day_intervals(theirs, day);
    if is_full_open(&local) {
        return tr::lng_info_hours_open_full();
    }
    let shown = if my {
        extract_day_intervals(mine, day)
    } else {
        local
    };
    if shown.list.is_empty() {
        return tr::lng_info_hours_closed();
    }
    let lines = shown
        .list
        .iter()
        .map(|i| format!("{} - {}", day_time(i.start), day_time(i.end)));
    lines.collect::<Vec<_>>().join("\n")
}

fn weekday(day: i32) -> String {
    match day {
        0 => tr::lng_hours_monday(),
        1 => tr::lng_hours_tuesday(),
        2 => tr::lng_hours_wednesday(),
        3 => tr::lng_hours_thursday(),
        4 => tr::lng_hours_friday(),
        5 => tr::lng_hours_saturday(),
        _ => tr::lng_hours_sunday(),
    }
}

/// What to show at `now`, seconds since Monday 0:00 on the clock of the reader, who is `my_offset`
/// seconds ahead of UTC. `my_time`: the days are in the time of the reader.
#[must_use]
pub fn hours_now(own: &OwnHours, now: i32, my_offset: i32, my_time: bool) -> Option<HoursNow> {
    let hours = own.hours.normalized();
    if !hours.is_enabled() {
        return None;
    }
    let theirs = &hours.intervals;
    let delta = own.utc_offset.map_or(0, |offset| my_offset - offset);
    let mine = shifted(theirs, delta);
    let mine_by_days = by_my_days(theirs, delta);
    let wait = opens_in(&mine, now);
    let today = now.div_euclid(SECONDS_PER_DAY).rem_euclid(7);
    let text = |day: i32| day_hours(theirs, &mine_by_days, my_time, day);
    let today_text = text(today);
    let when = match wait {
        0 => today_text.clone(),
        days if days >= 86_400 => tr::lng_info_hours_opens_in_days(i64::from(days / 86_400)),
        hours if hours >= 3600 => tr::lng_info_hours_opens_in_hours(i64::from(hours / 3600)),
        seconds => tr::lng_info_hours_opens_in_minutes(i64::from((seconds / 60).max(1))),
    };
    let next = (1..7).map(|skip| (today + skip) % 7);
    // `AreNonTrivialHours`: closed on some days or for a part of a day.
    let is_always = theirs.list.len() == 1
        && theirs.list[0].start == 0
        && theirs.list[0].end >= SECONDS_PER_WEEK - 60;
    Some(HoursNow {
        is_open: wait == 0,
        when,
        today: today_text,
        week: next.map(|day| (weekday(day), text(day))).collect(),
        can_switch: !is_always && mine != *theirs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_app_core::business::model::WorkingHours;

    const HOUR: i32 = 3600;

    /// Monday to Friday, nine to six, in a zone at `offset`.
    fn office(offset: i32) -> OwnHours {
        let list = (0..5)
            .map(|day| {
                let start = day * SECONDS_PER_DAY;
                WorkingInterval::new(start + 9 * HOUR, start + 18 * HOUR)
            })
            .collect();
        OwnHours {
            hours: WorkingHours {
                intervals: WorkingIntervals { list },
                timezone_id: "Europe/Kyiv".to_owned(),
            },
            utc_offset: Some(offset),
        }
    }

    #[test]
    fn open_closed_and_when_it_opens() {
        let own = office(0);
        let at = |day: i32, hour: i32| {
            hours_now(&own, day * SECONDS_PER_DAY + hour * HOUR, 0, false).expect("enabled")
        };
        let monday_noon = at(0, 12);
        assert!(monday_noon.is_open);
        assert_eq!(monday_noon.when, "09:00 - 18:00");
        assert_eq!(monday_noon.week.len(), 6);
        assert_eq!(monday_noon.week[0].0, "Tuesday");
        assert_eq!(monday_noon.week[4], ("Saturday".into(), "closed".into()));
        let monday_early = at(0, 7);
        assert!(!monday_early.is_open);
        assert_eq!(monday_early.when, "opens in 2 hours");
        // Over the end of the week.
        assert_eq!(at(6, 20).when, "opens in 13 hours");
        assert_eq!(at(5, 8).when, "opens in 2 days");
        assert_eq!(at(5, 8).today, "closed");
    }

    #[test]
    fn the_clock_of_the_reader_counts() {
        // The business is at UTC+2, the reader at UTC+5: it opens at noon for the reader.
        let own = office(2 * HOUR);
        let at = |hour: i32, my: bool| hours_now(&own, hour * HOUR, 5 * HOUR, my).expect("enabled");
        assert!(!at(11, true).is_open);
        assert!(at(12, true).is_open);
        assert!(at(20, false).is_open);
        assert!(!at(21, false).is_open);
        assert_eq!(at(13, true).today, "12:00 - 21:00");
        assert_eq!(at(13, false).today, "09:00 - 18:00");
        assert!(at(13, true).can_switch);
        // West of the business Monday morning becomes Sunday evening.
        let west = hours_now(&own, 6 * SECONDS_PER_DAY + 23 * HOUR, -8 * HOUR, true);
        let west = west.expect("enabled");
        assert!(west.is_open, "Monday 9:00 there is Sunday 23:00 here");
    }

    #[test]
    fn always_open_and_never_set() {
        let mut own = office(0);
        own.hours.intervals.list = vec![WorkingInterval::new(0, SECONDS_PER_WEEK)];
        own.utc_offset = Some(3 * HOUR);
        let now = hours_now(&own, HOUR, 0, true).expect("enabled");
        assert!(now.is_open);
        assert_eq!(now.when, "open 24 hours");
        assert!(!now.can_switch);
        assert_eq!(hours_now(&OwnHours::default(), 0, 0, true), None);
    }
}
