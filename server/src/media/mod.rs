//! Media files, their probes and streams: what a scan writes, and the search
//! over them.
//!
//! A scan walks a library and, for each file, either probes it (new or
//! changed) and saves the outcome, or just marks it seen (unchanged). Once the
//! library scan completes, files it didn't see are swept. Each save is one
//! transaction, so a file's probe and streams are always replaced together.

mod search;
mod streams;

use std::time::Duration;

use sqlx::{SqliteConnection, SqlitePool};

pub use search::{SearchHit, search};

use crate::ids::{LibraryId, MediaFileId};
use crate::probe::{PARSER_VERSION, ProbeOutput};
use crate::timestamp::Timestamp;

/// What says whether a file changed since it was last probed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct Fingerprint {
    pub size_bytes: i64,
    /// The file's mtime.
    pub modified_at: Timestamp,
}

/// A file a scan found, about to be saved with its probe's outcome.
#[derive(Debug, Clone, Copy)]
pub struct FoundFile<'a> {
    pub library_id: LibraryId,
    pub path: &'a str,
    pub fingerprint: Fingerprint,
}

/// A successful probe of a [`FoundFile`].
#[derive(Debug, Clone, Copy)]
pub struct Probed<'a> {
    pub output: &'a ProbeOutput,
    pub ffprobe_version: &'a str,
    /// When it ran, which is also when the file was seen.
    pub at: Timestamp,
    pub took: Duration,
}

/// What a scan needs to know about a file already in the database to decide
/// whether to probe it again.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct KnownFile {
    pub id: MediaFileId,
    pub path: String,
    #[sqlx(flatten)]
    pub fingerprint: Fingerprint,
    /// The parser version of its probe, or `None` if its latest probe failed.
    pub parser_version: Option<u32>,
}

/// Every file in a library, for a scan to compare its walk against.
pub async fn known_files(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<KnownFile>, sqlx::Error> {
    sqlx::query_as(
        "SELECT media_files.id, media_files.path, media_files.size_bytes, \
                media_files.modified_at, probes.parser_version \
         FROM media_files \
         LEFT JOIN probes ON probes.media_file_id = media_files.id \
         WHERE media_files.library_id = ?",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
}

/// Saves a file and its probe, replacing any earlier probe and streams.
pub async fn save_probed(
    pool: &SqlitePool,
    file: &FoundFile<'_>,
    probe: &Probed<'_>,
) -> Result<MediaFileId, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    let id = upsert(&mut tx, file, None, probe.at).await?;
    delete_probe(&mut tx, id).await?;

    let metadata = &probe.output.metadata;
    sqlx::query(
        "INSERT INTO probes (media_file_id, ffprobe_version, parser_version, took_ms, \
                             container, duration_ms, bit_rate_bps, raw_json) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(probe.ffprobe_version)
    .bind(PARSER_VERSION)
    .bind(millis(probe.took))
    .bind(metadata.container.as_str())
    .bind(metadata.duration_ms.and_then(int))
    .bind(metadata.bit_rate_bps.and_then(int))
    .bind(&probe.output.raw_json)
    .execute(&mut *tx)
    .await?;

    streams::insert(&mut tx, id, metadata).await?;

    tx.commit().await?;

    Ok(id)
}

/// Saves a file whose probe failed, with the reason. Any earlier probe and
/// streams are removed: they describe a file that has since changed.
pub async fn save_failed(
    pool: &SqlitePool,
    file: &FoundFile<'_>,
    error: &str,
    at: Timestamp,
) -> Result<MediaFileId, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    let id = upsert(&mut tx, file, Some(error), at).await?;
    delete_probe(&mut tx, id).await?;

    tx.commit().await?;

    Ok(id)
}

/// Records that a scan found these files unchanged.
pub async fn mark_seen(
    pool: &SqlitePool,
    ids: &[MediaFileId],
    at: Timestamp,
) -> Result<u64, sqlx::Error> {
    if ids.is_empty() {
        return Ok(0);
    }

    // One parameter however many ids there are, rather than one each and
    // SQLite's limit on how many a statement can have.
    let ids = serde_json::to_string(ids).map_err(|error| sqlx::Error::Encode(error.into()))?;

    let result = sqlx::query(
        "UPDATE media_files SET last_seen_at = ?1 \
         WHERE id IN (SELECT value FROM json_each(?2))",
    )
    .bind(at)
    .bind(ids)
    .execute(pool)
    .await?;

    Ok(result.rows_affected())
}

/// Deletes the library's files that haven't been seen since `since`, the start
/// of a library scan that just completed. Returns how many were deleted.
///
/// Only call this after a library scan completes: after a failed or cancelled
/// one, an unseen file may simply not have been reached.
pub async fn sweep_unseen(
    pool: &SqlitePool,
    library_id: LibraryId,
    since: Timestamp,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query("DELETE FROM media_files WHERE library_id = ? AND last_seen_at < ?")
        .bind(library_id)
        .bind(since)
        .execute(pool)
        .await?;

    Ok(result.rows_affected())
}

/// Inserts the file, or updates it if its path is known (keeping its id).
async fn upsert(
    conn: &mut SqliteConnection,
    file: &FoundFile<'_>,
    probe_error: Option<&str>,
    at: Timestamp,
) -> Result<MediaFileId, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO media_files (id, library_id, path, size_bytes, modified_at, probe_error, \
                                  probed_at, last_seen_at, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?7, ?7) \
         ON CONFLICT (path) DO UPDATE SET \
             library_id = excluded.library_id, \
             size_bytes = excluded.size_bytes, \
             modified_at = excluded.modified_at, \
             probe_error = excluded.probe_error, \
             probed_at = excluded.probed_at, \
             last_seen_at = excluded.last_seen_at, \
             updated_at = excluded.updated_at \
         RETURNING id",
    )
    .bind(MediaFileId::generate())
    .bind(file.library_id)
    .bind(file.path)
    .bind(file.fingerprint.size_bytes)
    .bind(file.fingerprint.modified_at)
    .bind(probe_error)
    .bind(at)
    .fetch_one(conn)
    .await
}

/// Its streams go with it.
async fn delete_probe(conn: &mut SqliteConnection, id: MediaFileId) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM probes WHERE media_file_id = ?")
        .bind(id)
        .execute(conn)
        .await?;

    Ok(())
}

/// SQLite integers are signed. A value past `i64::MAX` isn't a real duration
/// or bit rate, so it's stored as unknown.
fn int(value: u64) -> Option<i64> {
    i64::try_from(value).ok()
}

fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests;
