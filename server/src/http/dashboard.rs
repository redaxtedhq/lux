//! `GET /api/dashboard`: what's in the libraries, at a glance.

use axum::Router;
use axum::extract::State;
use axum::routing::get;

use super::ApiError;
use super::extract::Json;
use crate::dashboard::{self, Dashboard};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/dashboard", get(show))
}

/// `GET /api/dashboard`
async fn show(State(state): State<AppState>) -> Result<Json<Dashboard>, ApiError> {
    Ok(Json(dashboard::get(&state.db).await?))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use serde_json::Value;
    use tower::ServiceExt;

    use crate::http::router;
    use crate::state::AppState;

    #[tokio::test]
    async fn test_the_dashboard_of_an_empty_database() {
        let response = router(AppState::for_tests().await)
            .oneshot(Request::get("/api/dashboard").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["totals"]["files"], 0);
        assert_eq!(body["audits"]["files"], Value::Null);
        assert_eq!(body["recentlyProbed"], Value::Array(vec![]));
    }
}
