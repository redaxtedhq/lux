//! Media files, their probes and streams: what a scan writes, and reading
//! them back for the API (the list, search, one file).
//!
//! A scan walks a library and, for each file, either probes it (new or
//! changed) and saves the outcome, or just marks it seen (unchanged). Either
//! way the file is stamped with the library scan's id. Once the library scan
//! completes, files without that stamp are swept. Each save is one
//! transaction, so a file's probe and streams are always replaced together.

pub mod labels;
mod read;
mod search;
mod streams;

use std::time::Duration;

use sqlx::{SqliteConnection, SqlitePool};

pub use labels::Resolution;
pub use read::{
    AudioSummary, AudioTrack, FileFinding, Filter, MediaFile, MediaFileSummary, Probe, Report,
    SubtitleTrack, VideoSummary, VideoTrack, find, list, recently_probed, report,
};

use crate::ids::{LibraryId, LibraryScanId, MediaFileId};
use crate::probe::{PARSER_VERSION, ProbeOutput};
use crate::timestamp::Timestamp;

/// What says whether a file changed since it was last probed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct Fingerprint {
    pub size_bytes: i64,
    /// The file's mtime.
    pub modified_at: Timestamp,
}

/// A file a library scan found, about to be saved with its probe's outcome.
#[derive(Debug, Clone, Copy)]
pub struct FoundFile<'a> {
    pub library_id: LibraryId,
    pub scan_id: LibraryScanId,
    pub path: &'a str,
    pub fingerprint: Fingerprint,
}

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    /// Libraries can't nest, and a library whose path changes takes its files
    /// with it, so this means a file was found outside its library. Saving it
    /// would take it from the library that owns it.
    #[error("{path} belongs to another library")]
    OwnedByAnotherLibrary { path: String },

    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// What [`sweep_unseen`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sweep {
    /// Deleted this many files.
    Swept(u64),
    /// Deleted nothing: the walk found no files but the library has these
    /// stored. That's what an unmounted share looks like, so its files are
    /// kept rather than wiped.
    Skipped { stored: u64 },
}

/// A successful probe of a [`FoundFile`].
#[derive(Debug, Clone, Copy)]
pub struct Probed<'a> {
    pub output: &'a ProbeOutput,
    pub ffprobe_version: &'a str,
    /// When it ran.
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
) -> Result<MediaFileId, SaveError> {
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
) -> Result<MediaFileId, SaveError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;

    let id = upsert(&mut tx, file, Some(error), at).await?;
    delete_probe(&mut tx, id).await?;

    tx.commit().await?;

    Ok(id)
}

/// Records that a library scan found these files unchanged.
pub async fn mark_seen(
    pool: &SqlitePool,
    scan_id: LibraryScanId,
    ids: &[MediaFileId],
) -> Result<u64, sqlx::Error> {
    if ids.is_empty() {
        return Ok(0);
    }

    // One parameter however many ids there are, rather than one each and
    // SQLite's limit on how many a statement can have.
    let ids = serde_json::to_string(ids).map_err(|error| sqlx::Error::Encode(error.into()))?;

    let result = sqlx::query(
        "UPDATE media_files SET last_seen_scan_id = ?1 \
         WHERE id IN (SELECT value FROM json_each(?2))",
    )
    .bind(scan_id)
    .bind(ids)
    .execute(pool)
    .await?;

    Ok(result.rows_affected())
}

/// Deletes the library's files that library scan `scan_id` didn't find, once
/// it has completed. `found` is how many media files its walk found.
///
/// Only call this after a library scan completes: after a failed or cancelled
/// one, an unseen file may simply not have been reached. And it won't delete
/// anything after a walk that found nothing, when files are stored: see
/// [`Sweep::Skipped`].
///
/// Run it in a transaction, so the count and the delete see the same files;
/// the scan's runs it in the one that records the library scan completed.
pub async fn sweep_unseen(
    conn: &mut SqliteConnection,
    library_id: LibraryId,
    scan_id: LibraryScanId,
    found: u64,
) -> Result<Sweep, sqlx::Error> {
    if found == 0 {
        let stored: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM media_files WHERE library_id = ?")
                .bind(library_id)
                .fetch_one(&mut *conn)
                .await?;

        if stored > 0 {
            return Ok(Sweep::Skipped {
                stored: u64::try_from(stored).unwrap_or(0),
            });
        }
    }

    let result =
        sqlx::query("DELETE FROM media_files WHERE library_id = ? AND last_seen_scan_id IS NOT ?")
            .bind(library_id)
            .bind(scan_id)
            .execute(conn)
            .await?;

    Ok(Sweep::Swept(result.rows_affected()))
}

/// Inserts the file, or updates it if its path is known in the same library
/// (keeping its id).
async fn upsert(
    conn: &mut SqliteConnection,
    file: &FoundFile<'_>,
    probe_error: Option<&str>,
    at: Timestamp,
) -> Result<MediaFileId, SaveError> {
    let id = sqlx::query_scalar(
        "INSERT INTO media_files (id, library_id, path, size_bytes, modified_at, probe_error, \
                                  probed_at, last_seen_scan_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?7, ?7) \
         ON CONFLICT (path) DO UPDATE SET \
             size_bytes = excluded.size_bytes, \
             modified_at = excluded.modified_at, \
             probe_error = excluded.probe_error, \
             probed_at = excluded.probed_at, \
             last_seen_scan_id = excluded.last_seen_scan_id, \
             updated_at = excluded.updated_at \
         WHERE media_files.library_id = excluded.library_id \
         RETURNING id",
    )
    .bind(MediaFileId::generate())
    .bind(file.library_id)
    .bind(file.path)
    .bind(file.fingerprint.size_bytes)
    .bind(file.fingerprint.modified_at)
    .bind(probe_error)
    .bind(at)
    .bind(file.scan_id)
    .fetch_optional(conn)
    .await?;

    // The conflict's WHERE turned the insert into a no-op, so nothing came back.
    id.ok_or_else(|| SaveError::OwnedByAnotherLibrary {
        path: file.path.to_owned(),
    })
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
