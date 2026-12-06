//! `GET /api/backup`: a copy of the whole database, as a download.
//!
//! A `GET`, so that a plain link downloads it. It's mounted outside the JSON
//! endpoints' timeout: a large database takes a while to copy and to send.
//! The download stops when the server begins to stop.

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::StreamExt;
use tokio_util::io::ReaderStream;

use super::ApiError;
use crate::backup::{self, BackupError};
use crate::state::AppState;
use crate::timestamp::Timestamp;

pub fn routes() -> Router<AppState> {
    Router::new().route("/backup", get(download))
}

/// `GET /api/backup`: the database as `lux-YYYY-MM-DD.sqlite` (the date in
/// UTC). `409 backup_running` while another copy is being made.
async fn download(State(state): State<AppState>) -> Result<Response, ApiError> {
    let making = state.backups.begin().ok_or(ApiError::BackupRunning)?;
    let backup = backup::make(&state.db, making).await?;

    let date = Timestamp::now().to_string();
    let name = format!("lux-{}.sqlite", date.get(..10).unwrap_or("backup"));

    Ok((
        [
            (header::CONTENT_TYPE, "application/vnd.sqlite3".to_owned()),
            (header::CONTENT_LENGTH, backup.size_bytes.to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        // Cut short when the server begins to stop, which waits for every
        // response to finish: a slow download would hold it up.
        Body::from_stream(ReaderStream::new(backup.file).take_until(state.jobs.stopping())),
    )
        .into_response())
}

impl From<BackupError> for ApiError {
    fn from(error: BackupError) -> Self {
        match error {
            BackupError::Database(error) => error.into(),
            BackupError::InMemory | BackupError::Stopped | BackupError::Io { .. } => {
                tracing::error!(%error, "couldn't make a backup");
                Self::Internal
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use crate::http::router;
    use crate::probe::Ffprobe;
    use crate::state::AppState;

    #[tokio::test]
    async fn test_the_database_downloads_as_a_file() {
        // A file database: an in-memory one has no file to copy.
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::open(&dir.path().join("lux.db")).await.unwrap();
        let state = AppState::new(db, Ffprobe::unchecked("9.9.9-test"), 1);

        let response = router(state)
            .oneshot(Request::get("/api/backup").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers().clone();
        assert_eq!(headers[header::CONTENT_TYPE], "application/vnd.sqlite3");
        let disposition = headers[header::CONTENT_DISPOSITION].to_str().unwrap();
        assert!(
            disposition.starts_with("attachment; filename=\"lux-20"),
            "{disposition}"
        );
        assert!(disposition.ends_with(".sqlite\""), "{disposition}");
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            headers[header::CONTENT_LENGTH],
            bytes.len().to_string().as_str()
        );
        assert!(bytes.starts_with(b"SQLite format 3\0"));
    }

    #[tokio::test]
    async fn test_a_download_stops_when_the_server_does() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::open(&dir.path().join("lux.db")).await.unwrap();
        let state = AppState::new(db, Ffprobe::unchecked("9.9.9-test"), 1);
        state.jobs.begin_shutdown();

        let response = router(state)
            .oneshot(Request::get("/api/backup").body(Body::empty()).unwrap())
            .await
            .unwrap();

        let promised: usize = response.headers()[header::CONTENT_LENGTH]
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert!(promised > 0);
        assert!(bytes.len() < promised, "the body ends early");
    }

    #[tokio::test]
    async fn test_one_at_a_time() {
        let state = AppState::for_tests().await;
        let _making = state.backups.begin().unwrap();

        let response = router(state)
            .oneshot(Request::get("/api/backup").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::CONFLICT);
    }
}
