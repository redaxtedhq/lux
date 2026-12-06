//! What request handlers and background jobs share.

use std::sync::Arc;

use sqlx::SqlitePool;

use crate::probe::Ffprobe;

/// Cheap to clone: everything inside is shared.
#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub ffprobe: Arc<Ffprobe>,
}

impl AppState {
    pub fn new(db: SqlitePool, ffprobe: Ffprobe) -> Self {
        Self {
            db,
            ffprobe: Arc::new(ffprobe),
        }
    }

    /// State for handler tests: an empty in-memory database, and an ffprobe
    /// that's never run.
    #[cfg(test)]
    pub(crate) async fn for_tests() -> Self {
        let db = crate::db::open_in_memory()
            .await
            .expect("in-memory database");

        Self::new(db, Ffprobe::unchecked("9.9.9-test"))
    }
}
