//! The `audit_runs` and `audit_findings` tables.

use std::collections::HashMap;
use std::time::Instant;

use sqlx::{SqliteConnection, SqlitePool};
use tokio_util::sync::CancellationToken;

use super::rules::{RULES, Rule};
use super::{Audit, AuditRun, AuditRunStatus, Finding, Overview};
use crate::ids::AuditRunId;
use crate::pagination::{Page, PageRequest};
use crate::timestamp::Timestamp;

/// Why leftover runs from an earlier process are marked failed at startup.
const INTERRUPTED: &str = "the server stopped before it finished";

/// How [`evaluate`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evaluation {
    /// Every audit ran, and the run is recorded completed.
    Completed,
    /// `stop` was cancelled between two audits. Nothing was written; the run
    /// is still `running`, for the caller to record how it ended.
    Stopped,
}

/// Records a run, as `id`, started now.
pub async fn create(
    pool: &SqlitePool,
    id: AuditRunId,
    now: Timestamp,
) -> Result<AuditRun, sqlx::Error> {
    sqlx::query_as(
        "INSERT INTO audit_runs (id, status, started_at) VALUES (?, ?, ?) \
         RETURNING id, status, error, started_at, finished_at, finding_count",
    )
    .bind(id)
    .bind(AuditRunStatus::Running.as_str())
    .bind(now)
    .fetch_one(pool)
    .await
}

/// Runs every audit, replaces the findings with theirs, and records the run
/// completed, all in one transaction: the findings are from one moment, and
/// a failure leaves the previous ones as they were. It holds the database's
/// write lock throughout, which is a second or two on a large library.
pub async fn evaluate(
    pool: &SqlitePool,
    id: AuditRunId,
    stop: &CancellationToken,
) -> Result<Evaluation, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    sqlx::query("DELETE FROM audit_findings")
        .execute(&mut *tx)
        .await?;

    for rule in &RULES {
        if stop.is_cancelled() {
            // Dropping the transaction rolls it back.
            return Ok(Evaluation::Stopped);
        }

        let started = Instant::now();
        let found = insert_findings(&mut tx, rule).await?;
        tracing::debug!(
            audit = rule.slug,
            findings = found,
            took_ms = started.elapsed().as_millis(),
            "audit ran"
        );
    }

    sqlx::query(
        "UPDATE audit_runs \
         SET status = ?, finished_at = ?, finding_count = (SELECT COUNT(*) FROM audit_findings) \
         WHERE id = ? AND status = ?",
    )
    .bind(AuditRunStatus::Completed.as_str())
    .bind(Timestamp::now())
    .bind(id)
    .bind(AuditRunStatus::Running.as_str())
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(Evaluation::Completed)
}

async fn insert_findings(conn: &mut SqliteConnection, rule: &Rule) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(rule.insert)
        .bind(rule.slug)
        .execute(conn)
        .await?;

    Ok(result.rows_affected())
}

/// Records a running run as failed, with a clause that follows "Couldn't run
/// the audits: ".
pub async fn record_failure(
    pool: &SqlitePool,
    id: AuditRunId,
    error: &str,
    now: Timestamp,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE audit_runs SET status = ?, error = ?, finished_at = ? WHERE id = ? AND status = ?",
    )
    .bind(AuditRunStatus::Failed.as_str())
    .bind(error)
    .bind(now)
    .bind(id)
    .bind(AuditRunStatus::Running.as_str())
    .execute(pool)
    .await?;

    Ok(())
}

/// Marks runs an earlier process left unfinished as failed, and returns how
/// many there were. Run at startup, before any job can start: they're never
/// resumed.
pub async fn mark_interrupted(pool: &SqlitePool, now: Timestamp) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE audit_runs SET status = ?, error = ?, finished_at = ? WHERE status = ?",
    )
    .bind(AuditRunStatus::Failed.as_str())
    .bind(INTERRUPTED)
    .bind(now)
    .bind(AuditRunStatus::Running.as_str())
    .execute(pool)
    .await?;

    Ok(result.rows_affected())
}

pub async fn find_run<'c, E>(executor: E, id: AuditRunId) -> Result<Option<AuditRun>, sqlx::Error>
where
    E: sqlx::Executor<'c, Database = sqlx::Sqlite>,
{
    sqlx::query_as("SELECT id, status, error, started_at, finished_at, finding_count FROM audit_runs WHERE id = ?")
        .bind(id)
        .fetch_optional(executor)
        .await
}

/// Every audit, with how many files break it.
pub async fn overview(pool: &SqlitePool) -> Result<Overview, sqlx::Error> {
    // One read transaction, so the run, the counts and the files compared
    // with it are from the same moment.
    let mut tx = pool.begin().await?;

    let (last_run, is_outdated) = findings_state(&mut tx).await?;
    let counts = match &last_run {
        Some(_) => Some(finding_counts(&mut tx).await?),
        None => None,
    };

    tx.commit().await?;

    let audits = RULES
        .iter()
        .map(|rule| {
            let count = counts
                .as_ref()
                .map(|counts| counts.get(rule.slug).copied().unwrap_or(0));
            Audit::new(rule, count)
        })
        .collect();

    Ok(Overview {
        last_run,
        is_outdated,
        audits,
    })
}

/// The run the findings are from (the latest that completed), and whether
/// files have changed since it started: [`Overview`]'s `last_run` and
/// `is_outdated`, read in the caller's transaction.
pub async fn findings_state(
    conn: &mut SqliteConnection,
) -> Result<(Option<AuditRun>, bool), sqlx::Error> {
    let last_run = last_completed(conn).await?;
    let is_outdated = match &last_run {
        Some(run) => changed_since(conn, run.started_at).await?,
        None => false,
    };

    Ok((last_run, is_outdated))
}

/// One audit, with how many files break it.
pub async fn summary(pool: &SqlitePool, rule: &Rule) -> Result<Audit, sqlx::Error> {
    let mut tx = pool.begin().await?;

    let count = match last_completed(&mut tx).await? {
        Some(_) => {
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM audit_findings WHERE audit = ?")
                    .bind(rule.slug)
                    .fetch_one(&mut *tx)
                    .await?;
            Some(non_negative(count))
        }
        None => None,
    };

    tx.commit().await?;

    Ok(Audit::new(rule, count))
}

/// A page of the files that break `rule`, by name (then path).
pub async fn findings(
    pool: &SqlitePool,
    rule: &Rule,
    page: PageRequest,
) -> Result<Page<Finding>, sqlx::Error> {
    let mut tx = pool.begin().await?;

    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_findings WHERE audit = ?")
        .bind(rule.slug)
        .fetch_one(&mut *tx)
        .await?;

    let results: Vec<Finding> = sqlx::query_as(
        "SELECT media_files.id AS media_file_id, media_files.name AS file_name, \
                media_files.path, libraries.id AS library_id, libraries.name AS library_name \
         FROM audit_findings \
         JOIN media_files ON media_files.id = audit_findings.media_file_id \
         JOIN libraries ON libraries.id = media_files.library_id \
         WHERE audit_findings.audit = ? \
         ORDER BY media_files.name COLLATE NOCASE, media_files.path \
         LIMIT ? OFFSET ?",
    )
    .bind(rule.slug)
    .bind(page.limit())
    .bind(page.offset())
    .fetch_all(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(Page::new(page, results, non_negative(total)))
}

async fn last_completed(conn: &mut SqliteConnection) -> Result<Option<AuditRun>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, status, error, started_at, finished_at, finding_count FROM audit_runs \
         WHERE status = ? ORDER BY finished_at DESC, id DESC LIMIT 1",
    )
    .bind(AuditRunStatus::Completed.as_str())
    .fetch_optional(conn)
    .await
}

async fn finding_counts(conn: &mut SqliteConnection) -> Result<HashMap<String, u64>, sqlx::Error> {
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT audit, COUNT(*) FROM audit_findings GROUP BY audit")
            .fetch_all(conn)
            .await?;

    Ok(rows
        .into_iter()
        .map(|(audit, count)| (audit, non_negative(count)))
        .collect())
}

/// A file was added, or probed again (changed, or newly failing), after
/// `since`. Scans and audit runs never overlap, so none was mid-way through
/// being saved while the run read.
async fn changed_since(conn: &mut SqliteConnection, since: Timestamp) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM media_files WHERE updated_at > ?)")
        .bind(since)
        .fetch_one(conn)
        .await
}

fn non_negative(count: i64) -> u64 {
    u64::try_from(count).unwrap_or(0)
}
