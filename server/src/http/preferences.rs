//! `/api/preferences`: how the web app shows dates, times and numbers.

use axum::Router;
use axum::extract::State;
use axum::routing::get;

use super::ApiError;
use super::extract::Json;
use crate::preferences::{self, Preferences};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/preferences", get(show).put(update))
}

/// `GET /api/preferences`
async fn show(State(state): State<AppState>) -> Result<Json<Preferences>, ApiError> {
    Ok(Json(preferences::get(&state.db).await?))
}

/// `PUT /api/preferences`: replaces them all.
async fn update(
    State(state): State<AppState>,
    Json(new): Json<Preferences>,
) -> Result<Json<Preferences>, ApiError> {
    Ok(Json(preferences::save(&state.db, &new).await?))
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

    fn put(body: &Value) -> Request<Body> {
        Request::put("/api/preferences")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn test_show_and_replace() {
        let app = router(AppState::for_tests().await);

        let (status, shown) = send(
            &app,
            Request::get("/api/preferences")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            shown,
            json!({ "dateFormat": "month_day_year", "timeFormat": "twenty_four_hour", "numberFormat": "comma_period", "timeZone": null })
        );

        let new = json!({ "dateFormat": "year_month_day", "timeFormat": "twelve_hour", "numberFormat": "period_comma", "timeZone": "Asia/Tokyo" });
        let (status, saved) = send(&app, put(&new)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(saved, new);
    }

    #[tokio::test]
    async fn test_what_isnt_accepted() {
        let app = router(AppState::for_tests().await);
        let valid = json!({ "dateFormat": "year_month_day", "timeFormat": "twelve_hour", "numberFormat": "period_comma", "timeZone": null });

        let mut bad_zone = valid.clone();
        bad_zone["timeZone"] = json!("somewhere nice");
        let (status, body) = send(&app, put(&bad_zone)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["code"], "validation_failed");
        assert!(body["fields"]["timeZone"].is_string());

        // Values the form never offers, and missing or unknown fields. A
        // missing `timeZone` is null, as optional fields are elsewhere.
        let mut bad_format = valid.clone();
        bad_format["dateFormat"] = json!("dd.mm.yyyy");
        let mut missing = valid.clone();
        missing.as_object_mut().unwrap().remove("timeFormat");
        let mut extra = valid.clone();
        extra["theme"] = json!("dark");
        for body in [bad_format, missing, extra] {
            let (status, answer) = send(&app, put(&body)).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
            assert_eq!(answer["code"], "invalid_request", "{body}");
        }
    }
}
