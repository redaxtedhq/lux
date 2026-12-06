//! Audits: named rules over the probed metadata, and the media files that
//! break them (their findings).
//!
//! The rules are fixed, in code ([`rules::RULES`]). The user runs them all at
//! once, on demand: never after a scan, never on a timer. A run reads only the
//! stream tables, and writes only its own row and the findings, in one
//! transaction. Starting and following a run go through
//! [`crate::jobs::Jobs`], which runs one job at a time.

pub mod rules;
pub(crate) mod run;
mod store;

use serde::Serialize;

pub use rules::{RULES, Rule};
pub use store::{
    Evaluation, create, evaluate, find_run, findings, findings_state, mark_interrupted, overview,
    record_failure, summary,
};

use crate::ids::{AuditRunId, LibraryId, MediaFileId};
use crate::text_enum::text_enum;
use crate::timestamp::Timestamp;

/// How much an audit's findings matter, least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Worth knowing.
    Info,
    /// Worth fixing.
    Warning,
    /// Breaks playback somewhere, or looks bad.
    Error,
}

/// An audit, as the API shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Audit {
    pub slug: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub severity: Severity,
    /// How many files break it, as of the last completed run. `None` until a
    /// run has completed.
    pub finding_count: Option<u64>,
}

impl Audit {
    fn new(rule: &Rule, finding_count: Option<u64>) -> Self {
        Self {
            slug: rule.slug,
            name: rule.name,
            description: rule.description,
            severity: rule.severity,
            finding_count,
        }
    }
}

/// `GET /api/audits`: every audit, with what the last completed run found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    /// The run the findings are from: the latest that completed.
    pub last_run: Option<AuditRun>,
    /// Files have been added or probed again since that run started, so its
    /// findings may be out of date. Files removed since then have taken their
    /// findings with them.
    pub is_outdated: bool,
    /// In [`RULES`]'s order.
    pub audits: Vec<Audit>,
}

/// One run of every audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AuditRun {
    pub id: AuditRunId,
    #[sqlx(try_from = "String")]
    pub status: AuditRunStatus,
    /// Why it failed, as a clause that follows "Couldn't run the audits: ".
    pub error: Option<String>,
    pub started_at: Timestamp,
    pub finished_at: Option<Timestamp>,
    /// How many findings it recorded, counting a file once per audit it
    /// breaks. `None` unless it completed.
    pub finding_count: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditRunStatus {
    Running,
    /// Its findings replaced the previous run's.
    Completed,
    /// The previous run's findings stand.
    Failed,
}

text_enum!(AuditRunStatus {
    Running => "running",
    Completed => "completed",
    Failed => "failed",
});

/// A media file that breaks an audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub media_file_id: MediaFileId,
    /// The last component of `path`.
    pub file_name: String,
    pub path: String,
    pub library_id: LibraryId,
    pub library_name: String,
}

#[cfg(test)]
mod tests;
