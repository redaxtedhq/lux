//! A point in time, as stored: milliseconds since the Unix epoch, UTC.
//!
//! The API sends it as an ISO-8601 string in UTC with milliseconds, e.g.
//! `"2024-12-05T12:00:00.123Z"`.

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Serialize, Serializer};

const MILLIS_PER_DAY: i64 = 86_400_000;

/// 0000-01-01T00:00:00.000Z and 9999-12-31T23:59:59.999Z: the range a
/// four-digit ISO-8601 year can show.
const FIRST_SHOWABLE: i64 = -62_167_219_200_000;
const LAST_SHOWABLE: i64 = 253_402_300_799_999;

/// Milliseconds since 1970-01-01T00:00:00Z. Negative before it, which only a
/// file with a strange mtime would be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct Timestamp(i64);

impl Timestamp {
    pub fn now() -> Self {
        Self::from_system_time(SystemTime::now())
    }

    pub const fn from_millis(millis: i64) -> Self {
        Self(millis)
    }

    /// Clamps to the representable range (some 292 million years either way).
    pub fn from_system_time(time: SystemTime) -> Self {
        let millis = |duration: Duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX);

        match time.duration_since(UNIX_EPOCH) {
            Ok(after) => Self(millis(after)),
            Err(before) => Self(-millis(before.duration())),
        }
    }

    pub fn as_millis(self) -> i64 {
        self.0
    }
}

/// ISO-8601 in UTC, always with milliseconds. A time outside years 0000–9999
/// (only a file with a nonsensical mtime has one) is shown as the nearest end
/// of that range, so the output is always a valid ISO-8601 string.
impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let millis = self.0.clamp(FIRST_SHOWABLE, LAST_SHOWABLE);
        let (year, month, day) = civil_from_days(millis.div_euclid(MILLIS_PER_DAY));
        let of_day = millis.rem_euclid(MILLIS_PER_DAY);

        write!(
            f,
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
            of_day / 3_600_000,
            of_day / 60_000 % 60,
            of_day / 1_000 % 60,
            of_day % 1_000,
        )
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// The proleptic Gregorian date `days` after 1970-01-01, from Howard
/// Hinnant's `civil_from_days` (<https://howardhinnant.github.io/date_algorithms.html>).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    // Counted from 0000-03-01, so that the leap day ends each 400-year era.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    // Months counted from March.
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);

    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_from_system_time() {
        let after = UNIX_EPOCH + Duration::from_millis(1_733_400_000_123);
        let before = UNIX_EPOCH - Duration::from_millis(1500);

        assert_eq!(
            Timestamp::from_system_time(after).as_millis(),
            1_733_400_000_123
        );
        assert_eq!(Timestamp::from_system_time(before).as_millis(), -1500);
        assert_eq!(Timestamp::from_system_time(UNIX_EPOCH).as_millis(), 0);
    }

    #[test]
    fn test_displays_as_iso_8601_utc_with_milliseconds() {
        let cases = [
            (0, "1970-01-01T00:00:00.000Z"),
            (1_733_400_000_123, "2024-12-05T12:00:00.123Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (951_868_799_999, "2000-02-29T23:59:59.999Z"),
            (-1_500, "1969-12-31T23:59:58.500Z"),
            (FIRST_SHOWABLE, "0000-01-01T00:00:00.000Z"),
            (LAST_SHOWABLE, "9999-12-31T23:59:59.999Z"),
            (i64::MIN, "0000-01-01T00:00:00.000Z"),
            (i64::MAX, "9999-12-31T23:59:59.999Z"),
        ];

        for (millis, expected) in cases {
            assert_eq!(
                Timestamp::from_millis(millis).to_string(),
                expected,
                "{millis}"
            );
        }
    }

    #[test]
    fn test_serializes_as_a_string() {
        assert_eq!(
            serde_json::to_value(Timestamp::from_millis(0)).unwrap(),
            serde_json::json!("1970-01-01T00:00:00.000Z")
        );
    }

    #[test]
    fn test_now_is_after_the_project_started() {
        assert!(Timestamp::now() > Timestamp::from_millis(1_733_000_000_000));
    }
}
