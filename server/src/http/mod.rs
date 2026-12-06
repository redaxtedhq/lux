//! The HTTP surface: a JSON API under `/api`, and the web app everywhere else.

mod assets;
mod audits;
mod backup;
mod dashboard;
mod error;
pub mod events;
pub mod extract;
mod health;
mod history;
mod libraries;
mod media_files;
mod preferences;
mod request_id;
mod scans;

use std::any::Any;
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::request_id::{PropagateRequestIdLayer, RequestId, SetRequestIdLayer};
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

pub use error::ApiError;
pub use health::Health;

use crate::state::AppState;

/// Backstop for an API request that never completes. Nothing should come close
/// to this: every endpoint reads or writes a local SQLite file, and long-running
/// work (scans, audits) runs as a background job.
const API_TIMEOUT: Duration = Duration::from_secs(30);

/// Our request bodies are small JSON objects (a library root, some preferences).
const MAX_REQUEST_BODY_BYTES: usize = 64 * 1024;

/// The whole application, ready to serve.
pub fn router(state: AppState) -> Router {
    with_middleware(routes(state))
}

fn routes(state: AppState) -> Router {
    let api = Router::new()
        .route("/health", get(health::show))
        .merge(libraries::routes())
        .merge(scans::routes())
        .merge(audits::routes())
        .merge(dashboard::routes())
        .merge(history::routes())
        .merge(media_files::routes())
        .merge(preferences::routes())
        // Applies to the routes above, the JSON endpoints. Streams, which
        // run for as long as the client listens, are added after it.
        .layer(TimeoutLayer::with_status_code(
            StatusCode::SERVICE_UNAVAILABLE,
            API_TIMEOUT,
        ))
        .merge(events::routes())
        .merge(backup::routes())
        // Last, so it covers every route.
        .method_not_allowed_fallback(method_not_allowed);

    Router::new()
        .nest("/api", api)
        .fallback(fallback)
        .with_state(state)
}

/// Marks the API's answers (errors included) as not to be stored, unless they
/// say otherwise (the event stream does): they're live data, and a browser
/// that reuses an earlier answer for the same URL (WebKit can, for a request
/// identical to one just made) would show a job as running after it has
/// finished.
async fn no_store(request: axum::extract::Request, next: Next) -> Response {
    let path = request.uri().path();
    let is_api = path == "/api" || path.starts_with("/api/");
    let mut response = next.run(request).await;
    if is_api {
        response
            .headers_mut()
            .entry(header::CACHE_CONTROL)
            .or_insert(HeaderValue::from_static("no-store"));
    }
    response
}

async fn method_not_allowed(method: Method) -> ApiError {
    ApiError::MethodNotAllowed(method)
}

/// Unmatched API paths get a JSON 404. Everything else belongs to the web app.
///
/// Decided here rather than with a fallback on the nested router, because
/// `nest("/api", …)` doesn't match `/api/` and that would end up serving HTML.
async fn fallback(method: Method, uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") {
        return ApiError::RouteNotFound.into_response();
    }

    assets::serve::<assets::WebApp>(method, uri, headers).await
}

/// Wraps `routes` in the middleware every request passes through, outermost
/// first.
fn with_middleware(routes: Router) -> Router {
    routes
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES))
        .layer(
            ServiceBuilder::new()
                // Outermost, so it marks every answer, a panic's included.
                .layer(axum::middleware::from_fn(no_store))
                .layer(axum::middleware::map_request(request_id::discard_incoming))
                .layer(SetRequestIdLayer::x_request_id(request_id::ShortId))
                // Outside the panic handler, so a 500 still carries the id that
                // finds its log line.
                .layer(PropagateRequestIdLayer::x_request_id())
                .layer(TraceLayer::new_for_http().make_span_with(request_span))
                .layer(CatchPanicLayer::custom(panic_response)),
        )
}

fn request_span<B>(request: &Request<B>) -> tracing::Span {
    let id = request
        .extensions()
        .get::<RequestId>()
        .and_then(|id| id.header_value().to_str().ok())
        .unwrap_or_default();

    tracing::info_span!(
        "request",
        id,
        method = %request.method(),
        path = request.uri().path(),
    )
}

/// A panicking handler becomes a 500 with the usual error body, instead of a
/// severed connection.
fn panic_response(panic: Box<dyn Any + Send + 'static>) -> Response {
    let message = panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("(non-string panic payload)");

    tracing::error!(panic = message, "request handler panicked");

    ApiError::Internal.into_response()
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{HeaderValue, header};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::*;

    async fn app() -> Router {
        router(AppState::for_tests().await)
    }

    async fn send(app: Router, request: Request<Body>) -> Response {
        app.oneshot(request).await.expect("router is infallible")
    }

    fn get(uri: &str) -> Request<Body> {
        Request::get(uri).body(Body::empty()).unwrap()
    }

    async fn json_body(response: Response) -> serde_json::Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();

        serde_json::from_slice(&bytes).expect("body should be JSON")
    }

    #[tokio::test]
    async fn test_health_reports_the_build() {
        let response = send(app().await, get("/api/health")).await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            json_body(response).await,
            serde_json::json!({
                "version": crate::VERSION,
                "commit": crate::COMMIT,
                "ffprobeVersion": "9.9.9-test",
            })
        );
    }

    #[tokio::test]
    async fn test_every_response_carries_a_request_id() {
        let response = send(app().await, get("/api/health")).await;

        let id = response.headers().get("x-request-id").unwrap();

        assert!(!id.is_empty());
    }

    /// Ids end up in log lines, so we only trust our own.
    #[tokio::test]
    async fn test_client_supplied_request_ids_are_replaced() {
        let mut request = get("/api/health");
        request.headers_mut().insert(
            "x-request-id",
            HeaderValue::from_static("forged id=1 level=ERROR"),
        );

        let response = send(app().await, request).await;

        assert_ne!(
            response.headers()["x-request-id"],
            "forged id=1 level=ERROR"
        );
    }

    #[tokio::test]
    async fn test_unknown_api_routes_are_json_404s() {
        for uri in ["/api", "/api/", "/api/nope", "/api/health/extra"] {
            let response = send(app().await, get(uri)).await;

            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
            assert_eq!(
                json_body(response).await["code"],
                "route_not_found",
                "{uri}"
            );
        }
    }

    #[tokio::test]
    async fn test_api_answers_are_not_stored() {
        let requests = [
            (get("/api/health"), StatusCode::OK),
            (get("/api/audit-runs/active"), StatusCode::OK),
            (get("/api/nope"), StatusCode::NOT_FOUND),
            (
                Request::delete("/api/health").body(Body::empty()).unwrap(),
                StatusCode::METHOD_NOT_ALLOWED,
            ),
        ];
        for (request, status) in requests {
            let uri = request.uri().clone();
            let response = send(app().await, request).await;

            assert_eq!(response.status(), status, "{uri}");
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "no-store",
                "{uri}"
            );
        }

        // The web app's own files keep their caching.
        let response = send(app().await, get("/")).await;
        assert_ne!(
            response.headers().get(header::CACHE_CONTROL),
            Some(&HeaderValue::from_static("no-store"))
        );
    }

    #[tokio::test]
    async fn test_a_panicking_handler_becomes_a_json_500() {
        async fn boom() -> &'static str {
            panic!("kaboom")
        }
        let app = with_middleware(Router::new().route("/api/boom", axum::routing::get(boom)));

        let response = send(app, get("/api/boom")).await;

        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(response.headers().contains_key("x-request-id"));
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(json_body(response).await["code"], "internal");
    }

    #[tokio::test]
    async fn test_oversized_bodies_are_rejected() {
        let app = with_middleware(Router::new().route(
            "/api/echo",
            axum::routing::post(|body: String| async move { body }),
        ));
        let request = Request::post("/api/echo")
            .body(Body::from("x".repeat(MAX_REQUEST_BODY_BYTES + 1)))
            .unwrap();

        let response = send(app, request).await;

        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }
}
