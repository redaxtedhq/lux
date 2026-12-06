//! `/api/scans`: start a scan, follow it, and cancel it.
//!
//! A scan runs in the background, so starting and cancelling answer 202 with
//! the scan as it is then. `GET /api/scans/{id}` follows it: its counts are
//! live while it runs.

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};

use super::ApiError;
use super::extract::{Json, Path};
use crate::ids::ScanId;
use crate::jobs::{CancelError, StartError};
use crate::scans::{CreateError, Scan, StartScan};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/scans", post(start))
        .route("/scans/active", get(active))
        .route("/scans/{id}", get(show))
        .route("/scans/{id}/cancel", post(cancel))
}

/// `POST /api/scans`: 202 with the scan, which has started.
async fn start(
    State(state): State<AppState>,
    Json(request): Json<StartScan>,
) -> Result<impl IntoResponse, ApiError> {
    let scan = state.jobs.start_scan(request.target()).await?;
    let location = format!("/api/scans/{}", scan.id);

    Ok((
        StatusCode::ACCEPTED,
        [(header::LOCATION, location)],
        Json(scan),
    ))
}

/// `GET /api/scans/active`: the running scan, or `null`.
async fn active(State(state): State<AppState>) -> Result<Json<Option<Scan>>, ApiError> {
    Ok(Json(state.jobs.active_scan().await?))
}

/// `GET /api/scans/{id}`
async fn show(
    State(state): State<AppState>,
    Path(id): Path<ScanId>,
) -> Result<Json<Scan>, ApiError> {
    state
        .jobs
        .scan(id)
        .await?
        .map(Json)
        .ok_or(ApiError::ScanNotFound)
}

/// `POST /api/scans/{id}/cancel`: 202 with the scan, which is stopping (or,
/// rarely, has already stopped).
async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<ScanId>,
) -> Result<impl IntoResponse, ApiError> {
    let scan = state.jobs.cancel_scan(id).await?;

    Ok((StatusCode::ACCEPTED, Json(scan)))
}

impl From<StartError> for ApiError {
    fn from(error: StartError) -> Self {
        match error {
            StartError::ScanRunning => Self::ScanRunning,
            StartError::AuditRunning => Self::AuditRunning,
            StartError::ShuttingDown => Self::ShuttingDown,
            StartError::Create(CreateError::LibraryNotFound) => Self::LibraryNotFound,
            StartError::Create(CreateError::LibraryDisabled) => Self::LibraryDisabled,
            StartError::Create(CreateError::NoEnabledLibraries) => Self::NoEnabledLibraries,
            StartError::Create(CreateError::Database(error)) => error.into(),
        }
    }
}

impl From<CancelError> for ApiError {
    fn from(error: CancelError) -> Self {
        match error {
            CancelError::NotFound => Self::ScanNotFound,
            CancelError::Finished => Self::ScanFinished,
            CancelError::Database(error) => error.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::http::router;
    use crate::state::AppState;

    async fn send(app: &axum::Router, request: Request<Body>) -> (StatusCode, Value) {
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();

        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    fn post(uri: &str, body: &Value) -> Request<Body> {
        Request::post(uri)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    fn get(uri: &str) -> Request<Body> {
        Request::get(uri).body(Body::empty()).unwrap()
    }

    /// Adds a library at a new empty directory, and returns its id.
    async fn add_library(
        app: &axum::Router,
        dir: &std::path::Path,
        name: &str,
        enabled: bool,
    ) -> String {
        let path = dir.join(name);
        std::fs::create_dir(&path).unwrap();
        let (status, body) = send(
            app,
            post(
                "/api/libraries",
                &json!({ "name": name, "path": path, "isEnabled": enabled }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");

        body["id"].as_str().unwrap().to_owned()
    }

    async fn wait_until_finished(app: &axum::Router, id: &str) -> Value {
        for _ in 0..200 {
            let (_, scan) = send(app, get(&format!("/api/scans/{id}"))).await;
            if scan["status"] != "running" {
                return scan;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("scan {id} didn't finish");
    }

    /// An empty library needs no probes, so this runs without ffprobe.
    #[tokio::test]
    async fn test_start_follow_and_finish() {
        let app = router(AppState::for_tests().await);
        let dir = tempfile::tempdir().unwrap();
        let library_id = add_library(&app, dir.path(), "Movies", true).await;

        let (status, active) = send(&app, get("/api/scans/active")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(active, Value::Null);

        let response = app
            .clone()
            .oneshot(post("/api/scans", &json!({ "libraryId": library_id })))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let location = response.headers()["location"].to_str().unwrap().to_owned();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let started: Value = serde_json::from_slice(&bytes).unwrap();
        let id = started["id"].as_str().unwrap();
        assert_eq!(location, format!("/api/scans/{id}"));
        assert_eq!(started["libraryId"], library_id.as_str());
        assert_eq!(started["libraries"][0]["libraryName"], "Movies");

        let finished = wait_until_finished(&app, id).await;
        assert_eq!(finished["status"], "completed", "{finished}");
        assert_eq!(finished["isCancelling"], false);
        assert!(finished["finishedAt"].is_string());
        let library = &finished["libraries"][0];
        assert_eq!(library["status"], "completed", "{library}");
        assert_eq!(
            library["files"],
            json!({ "found": 0, "unchanged": 0, "toProbe": 0, "probed": 0, "failed": 0, "removed": 0 })
        );

        let (_, shown) = send(&app, get(&format!("/api/libraries/{library_id}"))).await;
        assert_eq!(
            shown["lastScannedAt"],
            finished["libraries"][0]["finishedAt"]
        );

        // Too late to cancel.
        let (status, body) =
            send(&app, post(&format!("/api/scans/{id}/cancel"), &json!(null))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], "scan_finished");
    }

    #[tokio::test]
    async fn test_what_cant_be_scanned() {
        let app = router(AppState::for_tests().await);
        let dir = tempfile::tempdir().unwrap();

        let (status, body) = send(&app, post("/api/scans", &json!({ "libraryId": null }))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], "no_enabled_libraries");

        let disabled = add_library(&app, dir.path(), "Music", false).await;
        let (status, body) =
            send(&app, post("/api/scans", &json!({ "libraryId": disabled }))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], "library_disabled");

        let unknown = crate::ids::LibraryId::generate().to_string();
        let (status, body) = send(&app, post("/api/scans", &json!({ "libraryId": unknown }))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "library_not_found");

        let (status, body) = send(&app, post("/api/scans", &json!({ "library": null }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["code"], "invalid_request");
    }

    #[tokio::test]
    async fn test_unknown_scans_are_404s() {
        let app = router(AppState::for_tests().await);
        let id = crate::ids::ScanId::generate();

        let (status, body) = send(&app, get(&format!("/api/scans/{id}"))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "scan_not_found");

        let (status, body) =
            send(&app, post(&format!("/api/scans/{id}/cancel"), &json!(null))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "scan_not_found");

        let (status, body) = send(&app, get("/api/scans/not-an-id")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "invalid_request");
    }
}
