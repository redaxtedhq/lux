//! `/api/audits` and `/api/audit-runs`: the audits with their findings, and
//! running them.
//!
//! An audit run is a background job like a scan, though a quick one: starting
//! it answers 202 with the run, and `GET /api/audit-runs/{id}` follows it. It
//! can't be cancelled.

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};

use super::ApiError;
use super::extract::{Json, Path, Query};
use crate::audits::{self, Audit, AuditRun, Finding, Overview, Rule};
use crate::ids::AuditRunId;
use crate::pagination::{Page, PageRequest};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/audits", get(list))
        .route("/audits/{slug}", get(show))
        .route("/audits/{slug}/findings", get(findings))
        .route("/audit-runs", post(start))
        .route("/audit-runs/active", get(active))
        .route("/audit-runs/{id}", get(show_run))
}

/// `GET /api/audits`
async fn list(State(state): State<AppState>) -> Result<Json<Overview>, ApiError> {
    Ok(Json(audits::overview(&state.db).await?))
}

/// `GET /api/audits/{slug}`
async fn show(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<Audit>, ApiError> {
    let rule = rule(&slug)?;

    Ok(Json(audits::summary(&state.db, rule).await?))
}

/// `GET /api/audits/{slug}/findings?page&pageSize`: the files that break it,
/// by name.
async fn findings(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(page): Query<PageRequest>,
) -> Result<Json<Page<Finding>>, ApiError> {
    let rule = rule(&slug)?;
    let page = page.check().map_err(|error| ApiError::InvalidRequest {
        status: StatusCode::BAD_REQUEST,
        message: error.to_string(),
    })?;

    Ok(Json(audits::findings(&state.db, rule, page).await?))
}

/// `POST /api/audit-runs`: 202 with the run, which has started (and may have
/// finished already).
async fn start(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let run = state.jobs.start_audit_run().await?;
    let location = format!("/api/audit-runs/{}", run.id);

    Ok((
        StatusCode::ACCEPTED,
        [(header::LOCATION, location)],
        Json(run),
    ))
}

/// `GET /api/audit-runs/active`: the running run, or `null`.
async fn active(State(state): State<AppState>) -> Result<Json<Option<AuditRun>>, ApiError> {
    Ok(Json(state.jobs.active_audit_run().await?))
}

/// `GET /api/audit-runs/{id}`
async fn show_run(
    State(state): State<AppState>,
    Path(id): Path<AuditRunId>,
) -> Result<Json<AuditRun>, ApiError> {
    state
        .jobs
        .audit_run(id)
        .await?
        .map(Json)
        .ok_or(ApiError::AuditRunNotFound)
}

fn rule(slug: &str) -> Result<&'static Rule, ApiError> {
    audits::rules::find(slug).ok_or(ApiError::AuditNotFound)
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

    fn get(uri: &str) -> Request<Body> {
        Request::get(uri).body(Body::empty()).unwrap()
    }

    fn post(uri: &str) -> Request<Body> {
        Request::post(uri)
            .header("content-type", "application/json")
            .body(Body::from("null"))
            .unwrap()
    }

    async fn wait_until_finished(app: &axum::Router, id: &str) -> Value {
        for _ in 0..200 {
            let (_, run) = send(app, get(&format!("/api/audit-runs/{id}"))).await;
            if run["status"] != "running" {
                return run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("audit run {id} didn't finish");
    }

    #[tokio::test]
    async fn test_audits_before_and_after_a_run() {
        let app = router(AppState::for_tests().await);

        let (status, overview) = send(&app, get("/api/audits")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(overview["lastRun"], Value::Null);
        assert_eq!(overview["isOutdated"], false);
        assert_eq!(overview["audits"].as_array().unwrap().len(), 11);
        assert_eq!(overview["audits"][0]["findingCount"], Value::Null);

        let (_, active) = send(&app, get("/api/audit-runs/active")).await;
        assert_eq!(active, Value::Null);

        let response = app.clone().oneshot(post("/api/audit-runs")).await.unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let location = response.headers()["location"].to_str().unwrap().to_owned();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let started: Value = serde_json::from_slice(&bytes).unwrap();
        let id = started["id"].as_str().unwrap();
        assert_eq!(location, format!("/api/audit-runs/{id}"));

        let finished = wait_until_finished(&app, id).await;
        assert_eq!(finished["status"], "completed", "{finished}");
        assert_eq!(finished["error"], Value::Null);

        let (_, overview) = send(&app, get("/api/audits")).await;
        assert_eq!(overview["lastRun"], finished);
        assert_eq!(overview["audits"][0]["findingCount"], 0);

        let (status, audit) = send(&app, get("/api/audits/dv-profile-5")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(audit["name"], "Dolby Vision profile 5");
        assert_eq!(audit["severity"], "error");
        assert_eq!(audit["findingCount"], 0);

        let (status, page) = send(&app, get("/api/audits/dv-profile-5/findings?page=2")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            page,
            json!({ "results": [], "total": 0, "page": 2, "pageSize": 50 })
        );
    }

    #[tokio::test]
    async fn test_unknown_audits_and_runs_are_404s() {
        let app = router(AppState::for_tests().await);

        for uri in ["/api/audits/nope", "/api/audits/nope/findings"] {
            let (status, body) = send(&app, get(uri)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
            assert_eq!(body["code"], "audit_not_found", "{uri}");
        }

        let id = crate::ids::AuditRunId::generate();
        let (status, body) = send(&app, get(&format!("/api/audit-runs/{id}"))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "audit_run_not_found");
    }

    #[tokio::test]
    async fn test_bad_page_requests_are_refused() {
        let app = router(AppState::for_tests().await);

        for query in [
            "page=0",
            "pageSize=0",
            "pageSize=201",
            "page=x",
            "sort=name",
        ] {
            let uri = format!("/api/audits/dv-profile-5/findings?{query}");
            let (status, body) = send(&app, get(&uri)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
            assert_eq!(body["code"], "invalid_request", "{query}");
        }
    }
}
