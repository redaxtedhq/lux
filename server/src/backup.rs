//! Backups: a copy of the whole database, made while the server runs.
//!
//! `VACUUM INTO` writes a consistent copy (one read transaction, so a scan
//! that's saving files doesn't tear it) into a temporary file beside the
//! database, where there's room for one. The file is opened and then
//! unlinked at once, so it's gone however the download ends, and the open
//! handle is what's sent.
//!
//! The copy runs in a task of its own, which holds the lock and cleans up:
//! SQLite goes on copying when whoever asked gives up, so neither may depend
//! on the request. A process that stops mid-copy leaves the file, which
//! [`remove_leftovers`] deletes at the next start.
//!
//! Restoring is done by hand: stop the server, and put the copy where
//! `LUX_DATABASE_PATH` points.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sqlx::SqlitePool;
use tokio::sync::{Mutex, OwnedMutexGuard};

/// Cheap to clone: every clone is the same lock.
#[derive(Debug, Clone, Default)]
pub struct Backups(Arc<Mutex<()>>);

/// Held while a copy is being made: one at a time, since each reads the whole
/// database and writes a file as large.
pub struct Making(#[allow(dead_code)] OwnedMutexGuard<()>);

/// The temporary copies' names: `.lux-backup-<uuid>.sqlite`.
const PREFIX: &str = ".lux-backup-";
const SUFFIX: &str = ".sqlite";

impl Backups {
    /// `None` while another copy is being made.
    pub fn begin(&self) -> Option<Making> {
        self.0.clone().try_lock_owned().ok().map(Making)
    }
}

/// A finished copy, ready to send.
pub struct Backup {
    /// Already unlinked: it goes once this is closed.
    pub file: tokio::fs::File,
    pub size_bytes: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error(transparent)]
    Database(#[from] sqlx::Error),

    /// `VACUUM INTO` copies an in-memory database into memory too, so there'd
    /// be nothing to send. Only tests use one.
    #[error("the database is in memory, so there's no file to copy it beside")]
    InMemory,

    /// The task making the copy panicked.
    #[error("the copy stopped unexpectedly")]
    Stopped,

    #[error("couldn't read the copy at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Makes a copy of the database. `making` shows no other copy is being made,
/// and is let go once this one is done, or has failed and been cleaned up,
/// even if the caller stops waiting.
pub async fn make(pool: &SqlitePool, making: Making) -> Result<Backup, BackupError> {
    let pool = pool.clone();

    tokio::spawn(async move {
        let made = copy(&pool).await;
        drop(making);
        made
    })
    .await
    .unwrap_or(Err(BackupError::Stopped))
}

/// Deletes the copies a process that stopped while making them left beside
/// the database, and returns how many there were. Run at startup, before a
/// copy can begin.
pub async fn remove_leftovers(pool: &SqlitePool) -> Result<u64, BackupError> {
    let dir = match directory(pool).await {
        Ok(dir) => dir,
        Err(BackupError::InMemory) => return Ok(0),
        Err(error) => return Err(error),
    };
    let io_error = |source| BackupError::Io {
        path: dir.clone(),
        source,
    };

    let mut removed = 0;
    let mut entries = tokio::fs::read_dir(&dir).await.map_err(io_error)?;
    while let Some(entry) = entries.next_entry().await.map_err(io_error)? {
        let name = entry.file_name();
        let is_copy = name
            .to_str()
            .is_some_and(|name| name.starts_with(PREFIX) && name.ends_with(SUFFIX));
        if is_copy {
            remove(&entry.path()).await;
            removed += 1;
        }
    }

    Ok(removed)
}

async fn copy(pool: &SqlitePool) -> Result<Backup, BackupError> {
    let path = directory(pool)
        .await?
        .join(format!("{PREFIX}{}{SUFFIX}", uuid::Uuid::now_v7()));
    let Some(text) = path.to_str() else {
        return Err(BackupError::Io {
            path,
            source: io::Error::new(io::ErrorKind::InvalidInput, "the path isn't UTF-8"),
        });
    };

    if let Err(error) = sqlx::query("VACUUM INTO ?").bind(text).execute(pool).await {
        // It may have written part of the file before it failed.
        remove(&path).await;
        return Err(error.into());
    }

    let opened = open(&path).await;
    remove(&path).await;

    opened.map_err(|source| BackupError::Io { path, source })
}

async fn open(path: &Path) -> io::Result<Backup> {
    let file = tokio::fs::File::open(path).await?;
    let size_bytes = file.metadata().await?.len();

    Ok(Backup { file, size_bytes })
}

async fn remove(path: &Path) {
    if let Err(error) = tokio::fs::remove_file(path).await
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %path.display(), "couldn't remove a backup's temporary file");
    }
}

/// The database file's directory.
async fn directory(pool: &SqlitePool) -> Result<PathBuf, BackupError> {
    let file: String =
        sqlx::query_scalar("SELECT file FROM pragma_database_list WHERE name = 'main'")
            .fetch_one(pool)
            .await?;

    match Path::new(&file).parent() {
        Some(parent) if !file.is_empty() => Ok(parent.to_path_buf()),
        _ => Err(BackupError::InMemory),
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncReadExt;

    use super::*;

    #[tokio::test]
    async fn test_a_copy_has_the_data_and_leaves_no_file_behind() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::open(&dir.path().join("lux.db")).await.unwrap();
        sqlx::query("UPDATE preferences SET time_zone = 'Europe/Berlin'")
            .execute(&pool)
            .await
            .unwrap();
        let backups = Backups::default();

        let making = backups.begin().unwrap();
        assert!(backups.begin().is_none(), "one at a time");
        let mut backup = make(&pool, making).await.unwrap();
        assert!(backups.begin().is_some());

        let mut bytes = Vec::new();
        backup.file.read_to_end(&mut bytes).await.unwrap();
        assert_eq!(bytes.len() as u64, backup.size_bytes);
        assert!(bytes.starts_with(b"SQLite format 3\0"));

        let mut names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert!(
            names.iter().all(|name| name.starts_with("lux.db")),
            "{names:?}"
        );

        // The copy opens, and has what was saved.
        let copy = dir.path().join("copy.db");
        std::fs::write(&copy, &bytes).unwrap();
        let restored = crate::db::open(&copy).await.unwrap();
        let zone: Option<String> = sqlx::query_scalar("SELECT time_zone FROM preferences")
            .fetch_one(&restored)
            .await
            .unwrap();
        assert_eq!(zone.as_deref(), Some("Europe/Berlin"));
    }

    #[tokio::test]
    async fn test_an_in_memory_database_is_refused() {
        let pool = crate::db::open_in_memory().await.unwrap();
        let making = Backups::default().begin().unwrap();

        assert!(matches!(
            make(&pool, making).await,
            Err(BackupError::InMemory)
        ));
        assert_eq!(remove_leftovers(&pool).await.unwrap(), 0);
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Giving up on a copy doesn't stop it: it finishes, cleans up and lets go
    /// of the lock by itself.
    #[tokio::test]
    async fn test_a_copy_nobody_waits_for_cleans_up_after_itself() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::open(&dir.path().join("lux.db")).await.unwrap();
        let backups = Backups::default();

        let making = backups.begin().unwrap();
        // Polled once, so the copy has started, then dropped.
        let gave_up = tokio::time::timeout(std::time::Duration::ZERO, make(&pool, making)).await;
        assert!(gave_up.is_err());

        for _ in 0..200 {
            if backups.begin().is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert!(backups.begin().is_some(), "the lock was let go");
        assert!(
            names(dir.path())
                .iter()
                .all(|name| name.starts_with("lux.db"))
        );
    }

    #[tokio::test]
    async fn test_leftover_copies_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::open(&dir.path().join("lux.db")).await.unwrap();
        std::fs::write(dir.path().join(".lux-backup-0193.sqlite"), b"partial").unwrap();
        std::fs::write(dir.path().join("keep.sqlite"), b"mine").unwrap();

        assert_eq!(remove_leftovers(&pool).await.unwrap(), 1);

        let names = names(dir.path());
        assert!(names.contains(&"keep.sqlite".to_owned()), "{names:?}");
        assert!(
            !names.iter().any(|name| name.starts_with(".lux-backup-")),
            "{names:?}"
        );
    }
}
