//! The SQLite database: opening it, and bringing its schema up to date.
//!
//! Migrations live in `server/migrations/` and are embedded in the binary, so a
//! container needs only a writable volume. They're applied in order on every
//! start. Once one has been merged it's immutable: sqlx checksums applied
//! migrations and refuses to start if a file changed underneath it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use sqlx::migrate::MigrateError;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
};

/// One writer at a time is all SQLite allows; the rest are readers, which WAL
/// lets run alongside it. A handful covers the web app plus a running scan.
const MAX_CONNECTIONS: u32 = 4;

/// How long a write waits for another to finish before failing with "database
/// is locked". Writes are short transactions, so this is a backstop.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error(
        "could not open the database at {}: {source}. Check that its directory exists and is writable{}, or set LUX_DATABASE_PATH to a file in one that is",
        path.display(),
        runs_as.as_deref().map(|user| format!(" by {user}, which Lūx runs as")).unwrap_or_default()
    )]
    Open {
        path: PathBuf,
        #[source]
        source: sqlx::Error,
        /// "uid 1000, gid 1000", where the OS says: in a container, the
        /// volume's owner is what usually needs fixing.
        runs_as: Option<String>,
    },

    #[error("could not apply database migrations: {0}")]
    Migrate(#[from] MigrateError),
}

/// Opens the database at `path`, creating it if needed, and applies any
/// pending migrations.
pub async fn open(path: &Path) -> Result<SqlitePool, DbError> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        // Readers don't block the writer or each other.
        .journal_mode(SqliteJournalMode::Wal)
        // Durable at every checkpoint rather than every commit: a power cut can
        // lose the last moments of a scan, which the next scan redoes, but
        // can't corrupt the database.
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(BUSY_TIMEOUT)
        .optimize_on_close(true, None);

    let pool = SqlitePoolOptions::new()
        .max_connections(MAX_CONNECTIONS)
        .connect_with(options)
        .await
        .map_err(|source| DbError::Open {
            path: path.to_owned(),
            source,
            runs_as: process_user(),
        })?;

    migrate(&pool).await?;

    Ok(pool)
}

/// A private, empty, migrated database that lives as long as the pool, for
/// tests.
///
/// An in-memory database exists only while a connection to it is open, so the
/// pool is pinned to one connection that is never closed.
pub async fn open_in_memory() -> Result<SqlitePool, DbError> {
    let options = SqliteConnectOptions::new()
        .in_memory(true)
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await
        .map_err(|source| DbError::Open {
            path: PathBuf::from(":memory:"),
            source,
            runs_as: None,
        })?;

    migrate(&pool).await?;

    Ok(pool)
}

/// The user and group this process runs as, as "uid 1000, gid 1000", read
/// from `/proc/self/status` (Linux only; the standard library doesn't say,
/// and `libc` would need `unsafe`).
fn process_user() -> Option<String> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    user_from_status(&status)
}

/// The effective ids, the second of the four on each line: real, effective,
/// saved, filesystem.
fn user_from_status(status: &str) -> Option<String> {
    let effective = |field: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(field))
            .and_then(|ids| ids.split_whitespace().nth(1))
            .map(str::to_owned)
    };

    Some(format!(
        "uid {}, gid {}",
        effective("Uid:")?,
        effective("Gid:")?
    ))
}

async fn migrate(pool: &SqlitePool) -> Result<(), MigrateError> {
    sqlx::migrate!("./migrations").run(pool).await
}

/// Writes that record how a background job ended are tried this many times,
/// a second apart, before giving up.
const RECORD_ATTEMPTS: u32 = 5;

/// Runs `write` until it succeeds, against a database that may be busy or
/// briefly failing, up to [`RECORD_ATTEMPTS`] times. `what` names it in the
/// log ("the end of the scan"). Returns whether it succeeded; failures are
/// logged.
pub async fn record_with_retries<F, Fut>(what: &str, mut write: F) -> bool
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<(), sqlx::Error>>,
{
    for attempt in 1..=RECORD_ATTEMPTS {
        match write().await {
            Ok(()) => return true,
            Err(error) if attempt < RECORD_ATTEMPTS => {
                tracing::warn!(%error, attempt, "couldn't record {what}; trying again");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            Err(error) => {
                tracing::error!(%error, "couldn't record {what}; giving up");
            }
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_migrations_create_the_schema() {
        let pool = open_in_memory().await.unwrap();

        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_schema WHERE type = 'table' \
             AND name NOT LIKE '\\_%' ESCAPE '\\' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
             AND name NOT LIKE 'media\\_files\\_search\\_%' ESCAPE '\\' \
             ORDER BY name",
        )
        .fetch_all(&pool)
        .await
        .unwrap();

        assert_eq!(
            tables,
            [
                "audio_streams",
                "audit_findings",
                "audit_runs",
                "libraries",
                "library_scans",
                "media_files",
                "media_files_search",
                "preferences",
                "probes",
                "scans",
                "subtitle_streams",
                "video_streams",
            ]
        );
    }

    #[tokio::test]
    async fn test_a_file_database_is_created_in_wal_mode_with_foreign_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lux.db");

        let pool = open(&path).await.unwrap();

        let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await
            .unwrap();
        let foreign_keys: bool = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await
            .unwrap();

        assert_eq!(journal_mode, "wal");
        assert!(foreign_keys);
        assert!(path.exists());

        // Opening it again finds the migrations already applied.
        pool.close().await;
        open(&path).await.unwrap();
    }

    #[test]
    fn test_user_from_status_reads_the_effective_ids() {
        let status =
            "Name:\tlux\nUmask:\t0022\nUid:\t99\t1000\t1000\t1000\nGid:\t100\t1000\t1000\t1000\n";

        assert_eq!(
            user_from_status(status).as_deref(),
            Some("uid 1000, gid 1000")
        );
        assert_eq!(user_from_status("Name:\tlux\n"), None);
    }

    #[tokio::test]
    async fn test_an_unwritable_location_names_the_setting() {
        let error = open(Path::new("/nonexistent/dir/lux.db"))
            .await
            .unwrap_err();

        let message = error.to_string();
        assert!(message.contains("/nonexistent/dir/lux.db"), "{message}");
        assert!(message.contains("LUX_DATABASE_PATH"), "{message}");
    }
}
