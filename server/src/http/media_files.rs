//! `/api/media-files`: the files the scans found, a search over them, and one
//! file with its probe.

use axum::Router;
use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use serde::Deserialize;

use super::ApiError;
use super::extract::{Json, Path, Query};
use crate::ids::{LibraryId, MediaFileId};
use crate::media::{self, Filter, MediaFile, MediaFileSummary, Report};
use crate::pagination::{Page, PageRequest};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/media-files", get(list))
        .route("/media-files/{id}", get(show))
        .route("/media-files/{id}/ffprobe", get(ffprobe))
}

/// The query string of `GET /api/media-files`. Every part is optional.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListQuery {
    page: Option<u32>,
    page_size: Option<u32>,
    /// Search text: files whose name or path has every word, best first.
    q: Option<String>,
    library_id: Option<LibraryId>,
    probe_failed: Option<bool>,
}

/// `GET /api/media-files?page&pageSize&q&libraryId&probeFailed`: by name, or
/// best match first with `q`.
async fn list(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Page<MediaFileSummary>>, ApiError> {
    let defaults = PageRequest::default();
    let page = PageRequest {
        page: query.page.unwrap_or(defaults.page),
        page_size: query.page_size.unwrap_or(defaults.page_size),
    }
    .check()?;
    let filter = Filter {
        text: query.q,
        library_id: query.library_id,
        probe_failed: query.probe_failed,
    };

    Ok(Json(media::list(&state.db, &filter, page).await?))
}

/// `GET /api/media-files/{id}`
async fn show(
    State(state): State<AppState>,
    Path(id): Path<MediaFileId>,
) -> Result<Json<MediaFile>, ApiError> {
    media::find(&state.db, id)
        .await?
        .map(Json)
        .ok_or(ApiError::MediaFileNotFound)
}

/// `GET /api/media-files/{id}/ffprobe`: the report as ffprobe wrote it.
async fn ffprobe(
    State(state): State<AppState>,
    Path(id): Path<MediaFileId>,
) -> Result<impl IntoResponse, ApiError> {
    match media::report(&state.db, id).await? {
        Report::Found(json) => Ok(([(header::CONTENT_TYPE, "application/json")], json)),
        Report::NotProbed => Err(ApiError::ProbeNotFound),
        Report::NoFile => Err(ApiError::MediaFileNotFound),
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
    use crate::ids::MediaFileId;
    use crate::state::AppState;

    async fn send(app: &axum::Router, uri: &str) -> (StatusCode, Value) {
        let response = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();

        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn test_an_empty_list() {
        let app = router(AppState::for_tests().await);

        let (status, body) = send(&app, "/api/media-files?q=heat&probeFailed=false&page=2").await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body,
            json!({ "results": [], "total": 0, "page": 2, "pageSize": 50 })
        );
    }

    #[tokio::test]
    async fn test_bad_requests_and_unknown_files() {
        let app = router(AppState::for_tests().await);

        for uri in [
            "/api/media-files?page=0",
            "/api/media-files?pageSize=500",
            "/api/media-files?probeFailed=maybe",
            "/api/media-files?libraryId=nope",
            "/api/media-files?sort=size",
        ] {
            let (status, body) = send(&app, uri).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
            assert_eq!(body["code"], "invalid_request", "{uri}");
        }

        let id = MediaFileId::generate();
        for uri in [
            format!("/api/media-files/{id}"),
            format!("/api/media-files/{id}/ffprobe"),
        ] {
            let (status, body) = send(&app, &uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert_eq!(body["code"], "media_file_not_found", "{uri}");
        }
    }
}
