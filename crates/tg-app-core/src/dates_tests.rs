use super::*;

#[test]
fn midnight_comes_when_the_clocks_have_changed() {
    // Kyiv: at 01:00 UTC on 2026-03-29 one hour is skipped, on 2026-10-25 one comes twice.
    let summer = |at: i64| i64::from((1_774_746_000..1_792_890_000).contains(&at));
    let offset = |at| 7200 + 3600 * summer(at);
    let from_midnight =
        |midnight| [0, 3600, 5 * 3600, 20 * 3600].map(|at| at + to_midnight(midnight + at, offset));
    assert_eq!(from_midnight(1_774_735_200), [23 * 3600; 4], "spring");
    assert_eq!(from_midnight(1_792_875_600), [25 * 3600; 4], "autumn");
    assert_eq!(
        from_midnight(1_790_000_000 / 86_400 * 86_400 - 10_800),
        [86_400; 4]
    );
}

/// The time zone is one for the whole process: one test sets it.
#[test]
fn dates_are_local_and_have_a_year_when_it_is_another_one() {
    // 2026-11-22 22:30 UTC, in a zone three hours to the east: the 23rd.
    const NOW: i64 = 1_795_386_600;
    const DAY: i64 = 86_400;
    tg_history::datetime::set_utc_offset_override(Some(3 * 3600));
    assert_eq!(local_date(NOW).day, 23);
    assert_eq!(day_of_month_full_at(NOW, NOW), "November 23");
    assert_eq!(day_of_month_at(NOW, NOW), "Nov 23");
    assert_eq!(
        day_of_month_full_at(NOW - 365 * DAY, NOW),
        "November 23, 2025"
    );
    assert_eq!(day_of_month_at(NOW - 365 * DAY, NOW), "Nov 23, 2025");
    assert_eq!(day_of_month_short_at(NOW - 5 * DAY, NOW), "Nov 18");
    assert_eq!(day_of_month_short_at(NOW - 365 * DAY, NOW), "23.11.25");
    assert_eq!(date_time_at(NOW, NOW), "Nov 23 at 1:30");
    assert_eq!(date_time_full_at(NOW, NOW), "November 23 at 1:30");
    assert_eq!(near_date_time_at(NOW, NOW), "today at 1:30");
    // Two hours before it was yesterday here, and the same day in UTC.
    assert_eq!(near_date_time_at(NOW - 7200, NOW), "yesterday at 23:30");
    assert_eq!(near_date_time_at(NOW - 5 * DAY, NOW), "18.11.26 at 1:30");
    assert_eq!(read_date_at(NOW - 5 * DAY, NOW), "Nov 18 at 1:30");
    assert_eq!(secs_to_midnight(NOW), 81_000);
    // "Today" moves on at the local midnight.
    assert_eq!(near_date_time_at(NOW, NOW + 81_000 - 1), "today at 1:30");
    assert_eq!(near_date_time_at(NOW, NOW + 81_000), "yesterday at 1:30");

    set_test_now(Some(NOW));
    assert_eq!(days_ago(0), "November 23");
    assert_eq!(days_ago(23), "October 31");
    assert_eq!(month_heading(NOW), "November");
    assert_eq!(month_heading(NOW - 365 * DAY), "November 2025");
    assert_eq!(month_of_year(2026, 11), "November 2026");
    assert_eq!(month_name(5), "May");
    assert_eq!(day_text(14, 5, Some(1995), false), "May 14, 1995");
    assert_eq!(day_text(3, 11, None, true), "November 3");
    assert_eq!(day_text(3, 13, None, true), "");
    assert_eq!(week_days()[0], "Mon");
    set_test_now(None);

    // A whole day of a chart, and a moment in it.
    assert_eq!(stats_day_month(1_700_006_400), "15 Nov");
    assert_eq!(stats_detailed(1_700_006_400), "Wed, 15 Nov 2023");
    assert_eq!(stats_detailed(1_700_058_600), "Wed, 15 Nov 17:30");
    tg_history::datetime::set_utc_offset_override(None);
}
