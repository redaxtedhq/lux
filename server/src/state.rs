//! What request handlers and background jobs share.

use std::sync::Arc;

use sqlx::SqlitePool;

use crate::backup::Backups;
use crate::jobs::Jobs;
use crate::probe::Ffprobe;

/// Cheap to clone: everything inside is shared.
#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub ffprobe: Arc<Ffprobe>,
    pub jobs: Jobs,
    pub backups: Backups,
}

impl AppState {
    /// `probe_concurrency` is how many files a scan probes at once.
    pub fn new(db: SqlitePool, ffprobe: Ffprobe, probe_concurrency: usize) -> Self {
        let ffprobe = Arc::new(ffprobe);

        Self {
            jobs: Jobs::new(db.clone(), ffprobe.clone(), probe_concurrency),
            db,
            ffprobe,
            backups: Backups::default(),
        }
    }

    /// State for handler tests: an empty in-memory database, and an ffprobe
    /// that's never run.
    #[cfg(test)]
    pub(crate) async fn for_tests() -> Self {
        let db = crate::db::open_in_memory()
            .await
            .expect("in-memory database");

        Self::new(db, Ffprobe::unchecked("9.9.9-test"), 1)
    }
}
