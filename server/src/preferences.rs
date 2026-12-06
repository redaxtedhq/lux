//! Preferences: how the web app shows dates, times and numbers.
//!
//! There's one set, stored in a one-row table. The server only keeps them; the
//! browser formats with them. They're replaced as a whole.

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::text_enum::text_enum;
use crate::validation::FieldErrors;

/// `GET /api/preferences`, and the body of `PUT /api/preferences`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Preferences {
    #[sqlx(try_from = "String")]
    pub date_format: DateFormat,
    #[sqlx(try_from = "String")]
    pub time_format: TimeFormat,
    #[sqlx(try_from = "String")]
    pub number_format: NumberFormat,
    /// An IANA time zone name, such as `"Europe/Berlin"`, or `None` for the
    /// browser's own.
    pub time_zone: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateFormat {
    /// Dec 6, 2026
    MonthDayYear,
    /// 6 Dec 2026
    DayMonthYear,
    /// 2026-12-06
    YearMonthDay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeFormat {
    /// 14:05
    TwentyFourHour,
    /// 2:05 PM
    TwelveHour,
}

/// How digits are grouped, and the decimal mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberFormat {
    /// 1,234.5
    CommaPeriod,
    /// 1.234,5
    PeriodComma,
    /// 1 234,5
    SpaceComma,
}

text_enum!(DateFormat {
    MonthDayYear => "month_day_year",
    DayMonthYear => "day_month_year",
    YearMonthDay => "year_month_day",
});

text_enum!(TimeFormat {
    TwentyFourHour => "twenty_four_hour",
    TwelveHour => "twelve_hour",
});

text_enum!(NumberFormat {
    CommaPeriod => "comma_period",
    PeriodComma => "period_comma",
    SpaceComma => "space_comma",
});

/// The longest IANA name is 32 characters; this leaves room.
const MAX_TIME_ZONE_LENGTH: usize = 64;

pub async fn get(pool: &SqlitePool) -> Result<Preferences, sqlx::Error> {
    sqlx::query_as(
        "SELECT date_format, time_format, number_format, time_zone FROM preferences WHERE id = 1",
    )
    .fetch_one(pool)
    .await
}

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("some fields are invalid")]
    Invalid(FieldErrors),

    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Checks `preferences` and replaces the stored ones with them. Returns them
/// as saved.
pub async fn save(pool: &SqlitePool, preferences: &Preferences) -> Result<Preferences, SaveError> {
    check(preferences).map_err(SaveError::Invalid)?;

    sqlx::query(
        "UPDATE preferences SET date_format = ?, time_format = ?, number_format = ?, \
                time_zone = ? WHERE id = 1",
    )
    .bind(preferences.date_format.as_str())
    .bind(preferences.time_format.as_str())
    .bind(preferences.number_format.as_str())
    .bind(&preferences.time_zone)
    .execute(pool)
    .await?;

    Ok(get(pool).await?)
}

/// The enums are checked by deserializing. A time zone is checked only for
/// the shape of an IANA name: the server has no time zone database, and the
/// web app offers the browser's list. A name the browser doesn't know is
/// shown in the browser's own zone instead.
fn check(preferences: &Preferences) -> Result<(), FieldErrors> {
    let mut errors = FieldErrors::new();

    if let Some(zone) = &preferences.time_zone
        && !is_time_zone_name(zone)
    {
        errors.add(
            "timeZone",
            "This isn't the name of a time zone, such as Europe/Berlin.",
        );
    }

    errors.into_result(())
}

/// `Area/Location` names, `UTC` and `Etc/GMT+5`: ASCII letters, digits, `_`,
/// `-` and `+`, in parts separated by single slashes.
fn is_time_zone_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_TIME_ZONE_LENGTH
        && name.split('/').all(|part| {
            !part.is_empty()
                && part.starts_with(|c: char| c.is_ascii_alphabetic())
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preferences(time_zone: Option<&str>) -> Preferences {
        Preferences {
            date_format: DateFormat::DayMonthYear,
            time_format: TimeFormat::TwelveHour,
            number_format: NumberFormat::SpaceComma,
            time_zone: time_zone.map(str::to_owned),
        }
    }

    #[tokio::test]
    async fn test_defaults_then_saved_values() {
        let pool = crate::db::open_in_memory().await.unwrap();

        assert_eq!(
            get(&pool).await.unwrap(),
            Preferences {
                date_format: DateFormat::MonthDayYear,
                time_format: TimeFormat::TwentyFourHour,
                number_format: NumberFormat::CommaPeriod,
                time_zone: None,
            }
        );

        let saved = save(&pool, &preferences(Some("America/Argentina/Buenos_Aires")))
            .await
            .unwrap();
        assert_eq!(saved, preferences(Some("America/Argentina/Buenos_Aires")));
        assert_eq!(get(&pool).await.unwrap(), saved);
    }

    #[test]
    fn test_time_zone_names() {
        for good in [
            "UTC",
            "Europe/Berlin",
            "Etc/GMT+5",
            "America/Port-au-Prince",
            "Asia/Ho_Chi_Minh",
        ] {
            assert!(is_time_zone_name(good), "{good}");
        }
        for bad in [
            "",
            "/Europe",
            "Europe/",
            "Europe//Berlin",
            "../etc/passwd",
            "Europe/Berlin ",
            "+05:00",
            "Ö/Ä",
        ] {
            assert!(!is_time_zone_name(bad), "{bad}");
        }
        assert!(!is_time_zone_name(&"A".repeat(65)));
    }

    #[tokio::test]
    async fn test_a_bad_time_zone_is_a_field_error() {
        let pool = crate::db::open_in_memory().await.unwrap();

        let Err(SaveError::Invalid(errors)) =
            save(&pool, &preferences(Some("Mars/Olympus Mons"))).await
        else {
            panic!("should be refused");
        };
        assert!(errors.contains("timeZone"));
        assert_eq!(get(&pool).await.unwrap().time_zone, None);
    }
}
