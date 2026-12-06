//! Typed ids, so a library's id can't be passed where a media file's is
//! expected.
//!
//! Each is a UUIDv7: random, but ordered by creation time, which keeps
//! inserts at the end of the primary key's index. Stored as hyphenated TEXT,
//! so they read the same in `sqlite3` as in the API.

use std::fmt;
use std::str::FromStr;

use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::sqlite::{Sqlite, SqliteArgumentsBuffer, SqliteTypeInfo, SqliteValueRef};
use sqlx::{Decode, Encode, Type};
use uuid::Uuid;
use uuid::fmt::Hyphenated;

macro_rules! id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
            serde::Serialize, serde::Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            pub fn generate() -> Self {
                Self(Uuid::now_v7())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0.hyphenated(), f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(value).map(Self)
            }
        }

        impl Type<Sqlite> for $name {
            fn type_info() -> SqliteTypeInfo {
                <Hyphenated as Type<Sqlite>>::type_info()
            }
        }

        impl Encode<'_, Sqlite> for $name {
            fn encode_by_ref(&self, buf: &mut SqliteArgumentsBuffer) -> Result<IsNull, BoxDynError> {
                self.0.hyphenated().encode_by_ref(buf)
            }
        }

        impl Decode<'_, Sqlite> for $name {
            fn decode(value: SqliteValueRef<'_>) -> Result<Self, BoxDynError> {
                Hyphenated::decode(value).map(|id| Self(id.into_uuid()))
            }
        }
    };
}

id!(LibraryId);
id!(MediaFileId);
id!(
    /// One user-started scan, of every enabled library or of one.
    ScanId
);
id!(
    /// One library's part of a scan. Files a library scan finds are marked
    /// with its id, which is how the ones it didn't find are told apart.
    LibraryScanId
);
id!(
    /// One user-started run of every audit.
    AuditRunId
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ids_round_trip_through_text() {
        let id = LibraryId::generate();
        let text = id.to_string();

        assert_eq!(text.len(), 36);
        assert_eq!(text.parse::<LibraryId>().unwrap(), id);
        assert_eq!(
            serde_json::to_value(id).unwrap(),
            serde_json::Value::String(text)
        );
    }

    #[test]
    fn test_ids_are_ordered_by_creation() {
        let first = MediaFileId::generate();
        let second = MediaFileId::generate();

        assert!(first < second);
    }

    #[tokio::test]
    async fn test_ids_are_stored_as_hyphenated_text() {
        let pool = crate::db::open_in_memory().await.unwrap();
        let id = LibraryId::generate();

        let (stored, kind): (LibraryId, String) = sqlx::query_as("SELECT ?1, typeof(?1)")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();

        assert_eq!(stored, id);
        assert_eq!(kind, "text");
    }
}
