//! The date a checker works with, and the calendar arithmetic LanguageTool's date filters need.
//!
//! Some rules depend on today's date: `FutureDateFilter` flags a past-tense verb next to a date that
//! lies ahead, `NewYearDateFilter` flags last year's number in January. `SystemTime::now()` panics
//! on `wasm32-unknown-unknown`, so the date is not read inside the matcher: it comes from a
//! [`Clock`] that the caller hands to [`IrMatcher::with_clock`](crate::IrMatcher::with_clock).
//!
//! - Without a clock, a native build uses [`SystemClock`] (the UTC date) and a wasm build has none.
//! - A rule that needs the date and has none to read is skipped, as if it were not in the grammar;
//!   rules that do not need it (a weekday check on a date with a year) still run.
//! - [`FixedClock`] gives tests and reproducible runs a fixed day.
//!
//! LanguageTool reads `Calendar.getInstance()`, i.e. the JVM's local date; the UTC date of
//! [`SystemClock`] differs from it only in the hours around midnight.

use std::fmt;

/// A calendar date (year, month 1-12, day 1-31) as written in the text: it is only a value to
/// compare, whether it exists is decided by [`Date::weekday`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    /// Year, 1 or later.
    pub year: i32,
    /// Month, 1 (January) to 12.
    pub month: u8,
    /// Day of the month, 1 to 31.
    pub day: u8,
}

impl Date {
    /// A date from its parts, or `None` when the day does not exist in that month and year
    /// (LanguageTool's `Calendar.setLenient(false)`).
    #[must_use]
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        let date = Self { year, month, day };
        date.weekday().map(|_| date)
    }

    /// The day of the week, or `None` for a date that does not exist.
    ///
    /// Follows `java.util.GregorianCalendar` with its default cut-over: dates up to 4 October 1582
    /// are Julian, 15 October 1582 and later Gregorian, and the ten days between do not exist.
    #[must_use]
    pub fn weekday(self) -> Option<Weekday> {
        let Self { year, month, day } = self;
        if year < 1 || !(1..=12).contains(&month) || day < 1 {
            return None;
        }
        let julian = (year, month, day) < (1582, 10, 15);
        if (year, month, day) > (1582, 10, 4) && julian {
            return None;
        }
        let leap = if julian {
            year % 4 == 0
        } else {
            (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
        };
        let in_month = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        if day > in_month {
            return None;
        }
        // Julian day number, then 0 = Sunday.
        let a = i64::from(14 - month) / 12;
        let y = i64::from(year) + 4800 - a;
        let m = i64::from(month) + 12 * a - 3;
        let base = i64::from(day) + (153 * m + 2) / 5 + 365 * y + y / 4;
        let jdn = if julian {
            base - 32083
        } else {
            base - y / 100 + y / 400 - 32045
        };
        Weekday::from_index(usize::try_from((jdn + 1).rem_euclid(7)).ok()?)
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// A day of the week, Sunday first as in `java.util.Calendar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weekday {
    Sunday,
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
}

impl Weekday {
    const ALL: [Self; 7] = [
        Self::Sunday,
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
    ];

    fn from_index(i: usize) -> Option<Self> {
        Self::ALL.get(i).copied()
    }
}

/// A source of today's date.
pub trait Clock: Send + Sync {
    /// Today's date, or `None` when the clock cannot tell (then rules that need it are skipped).
    fn today(&self) -> Option<Date>;
}

/// A clock that always says the same day.
#[derive(Debug, Clone, Copy)]
pub struct FixedClock(pub Date);

impl Clock for FixedClock {
    fn today(&self) -> Option<Date> {
        Some(self.0)
    }
}

/// The operating system's clock, as a UTC date. Not available on `wasm32-unknown-unknown`, where
/// `SystemTime::now()` panics: there the caller supplies a [`Clock`] (the web build reads the
/// browser's `Date`).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

#[cfg(not(target_arch = "wasm32"))]
impl Clock for SystemClock {
    fn today(&self) -> Option<Date> {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        let now = time::OffsetDateTime::from_unix_timestamp(i64::try_from(secs).ok()?).ok()?;
        Date::new(now.year(), u8::from(now.month()), now.day())
    }
}

#[cfg(test)]
mod tests {
    use super::{Date, Weekday};

    fn weekday(y: i32, m: u8, d: u8) -> Option<Weekday> {
        Date {
            year: y,
            month: m,
            day: d,
        }
        .weekday()
    }

    #[test]
    fn weekdays_follow_the_gregorian_calendar() {
        assert_eq!(weekday(2000, 1, 1), Some(Weekday::Saturday));
        assert_eq!(weekday(2014, 8, 23), Some(Weekday::Saturday));
        assert_eq!(weekday(2015, 9, 28), Some(Weekday::Monday));
        assert_eq!(weekday(1582, 10, 15), Some(Weekday::Friday));
    }

    #[test]
    fn dates_before_the_cut_over_are_julian_and_the_gap_does_not_exist() {
        // LT's `GregorianCalendar`: 4 October 1582 (Julian) was a Thursday, the next day is the
        // 15th; the Battle of Hastings, 14 October 1066 (Julian), was a Saturday.
        assert_eq!(weekday(1582, 10, 4), Some(Weekday::Thursday));
        assert_eq!(weekday(1582, 10, 10), None);
        assert_eq!(weekday(1066, 10, 14), Some(Weekday::Saturday));
        // 1500 is a leap year in the Julian calendar only.
        assert!(weekday(1500, 2, 29).is_some());
        assert_eq!(weekday(1700, 2, 29), None);
    }

    #[test]
    fn impossible_dates_do_not_exist() {
        for (y, m, d) in [
            (2014, 2, 29),
            (2014, 4, 31),
            (2014, 13, 1),
            (2014, 1, 0),
            (0, 1, 1),
        ] {
            assert_eq!(weekday(y, m, d), None, "{y}-{m}-{d}");
        }
        assert!(weekday(2016, 2, 29).is_some());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_system_clock_reports_a_plausible_day() {
        use super::{Clock, SystemClock};
        let today = SystemClock.today().expect("a date");
        assert!(today.year >= 2025, "{today}");
    }
}
