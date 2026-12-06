//! The `scans` and `library_scans` tables.
//!
//! A library scan's status changes in transactions that also read or write the
//! library, so it can't be moved or removed out from under a running one: see
//! [`begin_library`] and [`crate::libraries::edit`].

use sqlx::{SqliteConnection, SqlitePool};

use super::{FileCounts, LibraryScan, LibraryScanStatus, Scan, ScanStatus};
use crate::ids::{LibraryId, LibraryScanId, ScanId};
use crate::libraries::Library;
use crate::media::{self, Sweep};
use crate::timestamp::Timestamp;

/// Why leftover rows from an earlier process are marked failed at startup.
const INTERRUPTED: &str = "the server stopped before it finished";

/// What the user asked to scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Every enabled library.
    All,
    /// This one, which must be enabled.
    Library(LibraryId),
}

/// A scan that has been recorded and is ready to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub id: ScanId,
    /// In the order they're to run.
    pub library_scans: Vec<LibraryScanId>,
}

#[derive(Debug, thiserror::Error)]
pub enum CreateError {
    #[error("no library has this id")]
    LibraryNotFound,

    #[error("the library is disabled")]
    LibraryDisabled,

    #[error("no library is enabled")]
    NoEnabledLibraries,

    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// How a library scan ended, before it's recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ending {
    /// The walk and every probe finished. Recording it sweeps the files the
    /// walk didn't find, unless it found none at all.
    Completed,
    Cancelled,
    /// With a clause that follows "Couldn't scan Movies: ".
    Failed(String),
}

/// Records a scan of `target`, as `id`, with a pending library scan for each
/// library it covers (by name, for every enabled library).
pub async fn create(
    pool: &SqlitePool,
    id: ScanId,
    target: Target,
    now: Timestamp,
) -> Result<Plan, CreateError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    let libraries: Vec<LibraryId> = match target {
        Target::All => {
            let enabled: Vec<LibraryId> =
                sqlx::query_scalar("SELECT id FROM libraries WHERE is_enabled = 1 ORDER BY name")
                    .fetch_all(&mut *tx)
                    .await?;
            if enabled.is_empty() {
                return Err(CreateError::NoEnabledLibraries);
            }
            enabled
        }
        Target::Library(library_id) => {
            let is_enabled: Option<bool> =
                sqlx::query_scalar("SELECT is_enabled FROM libraries WHERE id = ?")
                    .bind(library_id)
                    .fetch_optional(&mut *tx)
                    .await?;
            match is_enabled {
                None => return Err(CreateError::LibraryNotFound),
                Some(false) => return Err(CreateError::LibraryDisabled),
                Some(true) => vec![library_id],
            }
        }
    };

    let chosen = match target {
        Target::All => None,
        Target::Library(library_id) => Some(library_id),
    };
    sqlx::query("INSERT INTO scans (id, library_id, status, started_at) VALUES (?, ?, ?, ?)")
        .bind(id)
        .bind(chosen)
        .bind(ScanStatus::Running.as_str())
        .bind(now)
        .execute(&mut *tx)
        .await?;

    let mut library_scans = Vec::with_capacity(libraries.len());
    for (position, library_id) in (0_u32..).zip(libraries) {
        let library_scan_id = LibraryScanId::generate();
        sqlx::query(
            "INSERT INTO library_scans (id, scan_id, library_id, position, status) \
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(library_scan_id)
        .bind(id)
        .bind(library_id)
        .bind(position)
        .bind(LibraryScanStatus::Pending.as_str())
        .execute(&mut *tx)
        .await?;
        library_scans.push(library_scan_id);
    }

    tx.commit().await?;

    Ok(Plan { id, library_scans })
}

/// Marks a pending library scan running, and returns its library as it is
/// now: a library moved while its scan waited is scanned at its new path.
///
/// `None` if the library scan is no longer pending, which means its library
/// was removed (taking the library scan with it) while it waited.
pub async fn begin_library(
    pool: &SqlitePool,
    id: LibraryScanId,
    now: Timestamp,
) -> Result<Option<Library>, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    let library: Option<Library> = sqlx::query_as(
        "SELECT libraries.id, libraries.name, libraries.path, libraries.is_enabled, \
                libraries.last_scanned_at, libraries.created_at, libraries.updated_at \
         FROM library_scans JOIN libraries ON libraries.id = library_scans.library_id \
         WHERE library_scans.id = ? AND library_scans.status = ?",
    )
    .bind(id)
    .bind(LibraryScanStatus::Pending.as_str())
    .fetch_optional(&mut *tx)
    .await?;

    if library.is_some() {
        sqlx::query("UPDATE library_scans SET status = ?, started_at = ? WHERE id = ?")
            .bind(LibraryScanStatus::Running.as_str())
            .bind(now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }

    Ok(library)
}

/// Records how a running library scan ended, with its counts, and returns the
/// status and counts it was recorded with.
///
/// A completed one sweeps the library's files it didn't find and sets the
/// library's `last_scanned_at`, in the same transaction. But if the walk found
/// no files while some are stored, the share is most likely unmounted: nothing
/// is swept, and the library scan is recorded as failed, saying so.
pub async fn finish_library(
    pool: &SqlitePool,
    id: LibraryScanId,
    library_id: LibraryId,
    ending: Ending,
    files: FileCounts,
    now: Timestamp,
) -> Result<(LibraryScanStatus, FileCounts), sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut files = files;

    let (status, error) = match ending {
        Ending::Completed => {
            match media::sweep_unseen(&mut tx, library_id, id, u64::from(files.found)).await? {
                Sweep::Swept(removed) => {
                    files.removed = u32::try_from(removed).unwrap_or(u32::MAX);
                    // Bookkeeping, like `last_seen_scan_id`: `updated_at` is
                    // for the user's changes.
                    sqlx::query("UPDATE libraries SET last_scanned_at = ? WHERE id = ?")
                        .bind(now)
                        .bind(library_id)
                        .execute(&mut *tx)
                        .await?;
                    (LibraryScanStatus::Completed, None)
                }
                Sweep::Skipped { stored } => (
                    LibraryScanStatus::Failed,
                    Some(format!(
                        "its directory has no media files, but {stored} {} stored from earlier \
                         scans. Is the share mounted? Nothing was removed",
                        if stored == 1 { "is" } else { "are" }
                    )),
                ),
            }
        }
        Ending::Cancelled => (LibraryScanStatus::Cancelled, None),
        Ending::Failed(error) => (LibraryScanStatus::Failed, Some(error)),
    };

    sqlx::query(
        "UPDATE library_scans SET status = ?, error = ?, finished_at = ?, found = ?, \
                unchanged = ?, to_probe = ?, probed = ?, failed = ?, removed = ? \
         WHERE id = ?",
    )
    .bind(status.as_str())
    .bind(error)
    .bind(now)
    .bind(files.found)
    .bind(files.unchanged)
    .bind(files.to_probe)
    .bind(files.probed)
    .bind(files.failed)
    .bind(files.removed)
    .bind(id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok((status, files))
}

/// Records how the scan ended. Library scans it didn't get to (or didn't
/// finish) end the same way: cancelled with a cancelled scan, failed
/// otherwise.
pub async fn finish(
    pool: &SqlitePool,
    id: ScanId,
    status: ScanStatus,
    error: Option<&str>,
    now: Timestamp,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    let (leftover_status, leftover_error) = match status {
        ScanStatus::Cancelled => (LibraryScanStatus::Cancelled, None),
        _ => (
            LibraryScanStatus::Failed,
            Some("the scan stopped before this library's part of it finished"),
        ),
    };
    sqlx::query(
        "UPDATE library_scans SET status = ?, error = ?, finished_at = ? \
         WHERE scan_id = ? AND status IN (?, ?)",
    )
    .bind(leftover_status.as_str())
    .bind(leftover_error)
    .bind(now)
    .bind(id)
    .bind(LibraryScanStatus::Pending.as_str())
    .bind(LibraryScanStatus::Running.as_str())
    .execute(&mut *tx)
    .await?;

    sqlx::query("UPDATE scans SET status = ?, error = ?, finished_at = ? WHERE id = ?")
        .bind(status.as_str())
        .bind(error)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;

    Ok(())
}

/// Marks scans and library scans an earlier process left unfinished as
/// failed, and returns how many scans there were. Run at startup, before any
/// scan can start: they're never resumed.
pub async fn mark_interrupted(pool: &SqlitePool, now: Timestamp) -> Result<u64, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    sqlx::query(
        "UPDATE library_scans SET status = ?, error = ?, finished_at = ? WHERE status IN (?, ?)",
    )
    .bind(LibraryScanStatus::Failed.as_str())
    .bind(INTERRUPTED)
    .bind(now)
    .bind(LibraryScanStatus::Pending.as_str())
    .bind(LibraryScanStatus::Running.as_str())
    .execute(&mut *tx)
    .await?;

    let scans =
        sqlx::query("UPDATE scans SET status = ?, error = ?, finished_at = ? WHERE status = ?")
            .bind(ScanStatus::Failed.as_str())
            .bind(INTERRUPTED)
            .bind(now)
            .bind(ScanStatus::Running.as_str())
            .execute(&mut *tx)
            .await?;

    tx.commit().await?;

    Ok(scans.rows_affected())
}

#[derive(sqlx::FromRow)]
struct ScanRow {
    id: ScanId,
    library_id: Option<LibraryId>,
    #[sqlx(try_from = "String")]
    status: ScanStatus,
    error: Option<String>,
    started_at: Timestamp,
    finished_at: Option<Timestamp>,
}

/// The scan with its library scans, as stored. Their counts are as of when
/// each finished: a running one's live counts are in memory.
pub async fn find(pool: &SqlitePool, id: ScanId) -> Result<Option<Scan>, sqlx::Error> {
    // One read transaction, so the scan and its library scans are from the
    // same moment.
    let mut tx = pool.begin().await?;
    let scan = find_in(&mut tx, id).await?;
    tx.commit().await?;

    Ok(scan)
}

/// [`find`], in the caller's transaction.
pub async fn find_in(conn: &mut SqliteConnection, id: ScanId) -> Result<Option<Scan>, sqlx::Error> {
    let row: Option<ScanRow> = sqlx::query_as(
        "SELECT id, library_id, status, error, started_at, finished_at FROM scans WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };

    let libraries: Vec<LibraryScan> = sqlx::query_as(
        "SELECT library_scans.id, library_scans.library_id, libraries.name AS library_name, \
                library_scans.status, library_scans.error, library_scans.started_at, \
                library_scans.finished_at, library_scans.found, library_scans.unchanged, \
                library_scans.to_probe, library_scans.probed, library_scans.failed, \
                library_scans.removed \
         FROM library_scans JOIN libraries ON libraries.id = library_scans.library_id \
         WHERE library_scans.scan_id = ? \
         ORDER BY library_scans.position",
    )
    .bind(id)
    .fetch_all(conn)
    .await?;

    Ok(Some(Scan {
        id: row.id,
        library_id: row.library_id,
        status: row.status,
        is_cancelling: false,
        error: row.error,
        started_at: row.started_at,
        finished_at: row.finished_at,
        libraries,
    }))
}
