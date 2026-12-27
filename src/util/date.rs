use time::{Date, Duration, Month, OffsetDateTime, Time};

/// Shift a date by the given number of months.
/// Ambiguous month-ends are shifted backwards as necessary.
///
/// # Panics
///
/// Panics if the result is outside the years -9999 to 9999.
pub fn shift_months(date: Date, months: i32) -> Date {
    let mut year = date.year() + (date.month() as i32 + months) / 12;
    let mut month = (date.month() as i32 + months) % 12;
    let mut day = date.day();

    if month < 1 {
        year -= 1;
        month += 12;
    }

    let month = u8::try_from(month)
        .ok()
        .and_then(|month| Month::try_from(month).ok())
        .expect("month is normalized to 1..=12");
    let month_days = month.length(year);

    day = day.min(month_days);
    Date::from_calendar_date(year, month, day).expect("day is limited to the length of the month")
}

/// Shift a date by the given number of years.
/// Ambiguous month-ends are shifted backwards as necessary.
///
/// # Panics
///
/// Panics if the result is outside the years -9999 to 9999.
pub fn shift_years(date: Date, years: i32) -> Date {
    shift_months(date, years * 12)
}

/// Shift a date to the monday of its week, plus/minus the given amount of weeks
pub fn shift_weeks_monday(date: Date, weeks: i32) -> Date {
    let days_since_monday = i64::from(date.weekday().number_days_from_monday());
    date + Duration::weeks(weeks.into()) - Duration::days(days_since_monday)
}

/// Get the last date with the given weekday (days after monday), which may be the given date
pub fn last_weekday(date: Date, days_from_monday: u8) -> Date {
    let days_back = (7 + date.weekday().number_days_from_monday() - days_from_monday % 7) % 7;
    date - Duration::days(days_back.into())
}

/// Get the current datetime without milli/micro/nanoseconds
pub fn now_sec() -> OffsetDateTime {
    let now = OffsetDateTime::now_utc();
    let time = Time::from_hms(now.hour(), now.minute(), now.second())
        .expect("hour, minute and second come from a valid time");
    now.replace_time(time)
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use time::macros::date;
    use time::Date;

    #[rstest]
    #[case::this_week(date!(2025-01-17), 0, date!(2025-01-13))]
    #[case::last_week(date!(2025-01-17), -1, date!(2025-01-06))]
    #[case::last_month(date!(2025-01-17), -4, date!(2024-12-16))]
    // January 1st to 3rd are in week 53 of 2026
    #[case::previous_iso_year(date!(2027-01-01), 0, date!(2026-12-28))]
    // December 29th is in week 1 of 2026
    #[case::next_iso_year(date!(2025-12-31), 0, date!(2025-12-29))]
    fn shift_weeks_monday(#[case] date: Date, #[case] weeks: i32, #[case] expect: Date) {
        let res = super::shift_weeks_monday(date, weeks);
        assert_eq!(res, expect);
    }

    #[rstest]
    #[case::same_day(date!(2025-01-17), 4, date!(2025-01-17))]
    #[case::this_week(date!(2025-01-17), 0, date!(2025-01-13))]
    #[case::previous_week(date!(2025-01-17), 5, date!(2025-01-11))]
    #[case::previous_iso_year(date!(2027-01-01), 3, date!(2026-12-31))]
    #[case::next_iso_year(date!(2025-12-31), 0, date!(2025-12-29))]
    fn last_weekday(#[case] date: Date, #[case] days_from_monday: u8, #[case] expect: Date) {
        let res = super::last_weekday(date, days_from_monday);
        assert_eq!(res, expect);
    }

    #[rstest]
    #[case::month_end(date!(2024-03-31), -1, date!(2024-02-29))]
    #[case::previous_year(date!(2025-01-17), -1, date!(2024-12-17))]
    #[case::two_years(date!(2025-01-17), -13, date!(2023-12-17))]
    fn shift_months(#[case] date: Date, #[case] months: i32, #[case] expect: Date) {
        let res = super::shift_months(date, months);
        assert_eq!(res, expect);
    }
}
