//! A point in time, as stored: milliseconds since the Unix epoch, UTC.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Milliseconds since 1970-01-01T00:00:00Z. Negative before it, which only a
/// file with a strange mtime would be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct Timestamp(i64);

impl Timestamp {
    pub fn now() -> Self {
        Self::from_system_time(SystemTime::now())
    }

    pub fn from_millis(millis: i64) -> Self {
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
    fn test_now_is_after_the_project_started() {
        assert!(Timestamp::now() > Timestamp::from_millis(1_733_000_000_000));
    }
}
