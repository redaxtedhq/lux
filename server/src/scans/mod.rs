//! Scans: finding a library's media files, probing the new and changed ones,
//! and forgetting the ones that are gone.
//!
//! A scan covers every enabled library, or one the user chose, as a library
//! scan per library, run one after another. A library scan:
//!
//! 1. walks the library's directory for media files and their fingerprints
//!    ([`walk`]);
//! 2. compares them with the files stored for the library: a file with the
//!    same fingerprint and parser version is unchanged, and is only marked
//!    seen; any other is probed ([`run`]);
//! 3. probes those a few at a time, saving each outcome as it arrives;
//! 4. once all that has completed, sweeps the stored files it didn't find, and
//!    records when the library was last scanned, in one transaction.
//!
//! Starting, cancelling and following a scan go through
//! [`crate::jobs::Jobs`], which runs one job at a time. This module holds the
//! pipeline and the `scans` and `library_scans` tables.

mod progress;
pub(crate) mod run;
mod store;
pub mod walk;

use serde::{Deserialize, Serialize};

pub use progress::{LibraryProgress, Progress};
pub use store::{
    CreateError, Ending, Plan, Target, begin_library, create, find, finish, finish_library,
    mark_interrupted,
};

use crate::ids::{LibraryId, LibraryScanId, ScanId};
use crate::timestamp::Timestamp;

/// What the user asks to scan: the body of `POST /api/scans`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartScan {
    /// One library, which must be enabled, or `None` for every enabled one.
    pub library_id: Option<LibraryId>,
}

impl StartScan {
    pub fn target(self) -> Target {
        self.library_id.map_or(Target::All, Target::Library)
    }
}

/// A scan, as the API shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scan {
    pub id: ScanId,
    /// The library the user chose to scan, or `None` for every enabled one.
    pub library_id: Option<LibraryId>,
    pub status: ScanStatus,
    /// Cancelling was asked for, and the scan is stopping.
    pub is_cancelling: bool,
    /// Why it failed, as a clause that follows "Couldn't finish the scan: ".
    pub error: Option<String>,
    pub started_at: Timestamp,
    pub finished_at: Option<Timestamp>,
    /// One per library, in the order they're scanned.
    pub libraries: Vec<LibraryScan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct LibraryScan {
    pub id: LibraryScanId,
    pub library_id: LibraryId,
    /// The library's current name.
    pub library_name: String,
    #[sqlx(try_from = "String")]
    pub status: LibraryScanStatus,
    /// Why it failed, as a clause that follows "Couldn't scan Movies: ".
    pub error: Option<String>,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    #[sqlx(flatten)]
    pub files: FileCounts,
}

/// What a library scan did with the files it found. See the `library_scans`
/// table for what each means.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct FileCounts {
    pub found: u32,
    pub unchanged: u32,
    /// `None` until the walk has finished.
    pub to_probe: Option<u32>,
    pub probed: u32,
    pub failed: u32,
    pub removed: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanStatus {
    Running,
    /// Every library scan ran, though some may have failed.
    Completed,
    Cancelled,
    /// The scan itself couldn't go on: the database failed, or the server
    /// stopped while it ran.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryScanStatus {
    /// Waiting for the library scans before it.
    Pending,
    Running,
    Completed,
    Cancelled,
    Failed,
}

/// A status that isn't one of the column's values. The table's CHECK
/// constraint rules it out, so this is a bug.
#[derive(Debug, thiserror::Error)]
#[error("unknown status {0:?}")]
pub struct UnknownStatus(String);

macro_rules! text_enum {
    ($name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        impl $name {
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            pub fn is_finished(self) -> bool {
                !matches!(self.as_str(), "pending" | "running")
            }
        }

        impl TryFrom<String> for $name {
            type Error = UnknownStatus;

            fn try_from(text: String) -> Result<Self, Self::Error> {
                match text.as_str() {
                    $($text => Ok(Self::$variant),)+
                    _ => Err(UnknownStatus(text)),
                }
            }
        }
    };
}

text_enum!(ScanStatus {
    Running => "running",
    Completed => "completed",
    Cancelled => "cancelled",
    Failed => "failed",
});

text_enum!(LibraryScanStatus {
    Pending => "pending",
    Running => "running",
    Completed => "completed",
    Cancelled => "cancelled",
    Failed => "failed",
});

#[cfg(test)]
mod tests;
