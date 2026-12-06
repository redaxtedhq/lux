//! Serves the web app: the Vite build in `web/dist`, embedded in release
//! binaries.
//!
//! Debug builds read the same files from disk on each request, so a rebuilt web
//! app shows up without recompiling the server.

use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::{EmbeddedFile, RustEmbed};

#[derive(RustEmbed)]
#[folder = "../web/dist/"]
// Lets the server compile before the web app has ever been built.
#[allow_missing = true]
pub struct WebApp;

/// Vite fingerprints everything under `assets/`, so those can be cached forever.
/// Everything else (above all `index.html`) is revalidated with its ETag.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const REVALIDATE: &str = "no-cache";

/// Fallback for every non-API path.
///
/// Real files are served as they are. Any other path is a client-side route, so
/// it gets `index.html` and the web app's router takes it from there.
pub async fn serve<Files: RustEmbed>(method: Method, uri: Uri, headers: HeaderMap) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::ALLOW, "GET, HEAD")],
        )
            .into_response();
    }

    let path = uri.path().trim_start_matches('/');

    if let Some(file) = Files::get(path).filter(|_| !path.is_empty()) {
        return file_response(path, &file, &headers);
    }

    // A missing `/assets/app-1234.js` must not be answered with HTML: the
    // browser would report a confusing parse error instead of a 404.
    if looks_like_a_file(path) {
        return StatusCode::NOT_FOUND.into_response();
    }

    match Files::get("index.html") {
        Some(index) => file_response("index.html", &index, &headers),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            "The web app hasn't been built. Run `just build-web`, or use `just dev` while developing.",
        )
            .into_response(),
    }
}

fn looks_like_a_file(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.contains('.'))
}

fn file_response(path: &str, file: &EmbeddedFile, request_headers: &HeaderMap) -> Response {
    let etag = etag(file);
    let cache_control = if path.starts_with("assets/") {
        IMMUTABLE
    } else {
        REVALIDATE
    };

    if matches_etag(request_headers, &etag) {
        return (
            StatusCode::NOT_MODIFIED,
            [
                (header::ETAG, etag),
                (header::CACHE_CONTROL, cache_control.into()),
            ],
        )
            .into_response();
    }

    (
        [
            (header::CONTENT_TYPE, file.metadata.mimetype().to_owned()),
            (header::ETAG, etag),
            (header::CACHE_CONTROL, cache_control.into()),
        ],
        file.data.clone(),
    )
        .into_response()
}

/// The first 16 bytes of the content hash rust-embed already computed.
fn etag(file: &EmbeddedFile) -> String {
    let hex: String = file.metadata.sha256_hash()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();

    format!("\"{hex}\"")
}

fn matches_etag(request_headers: &HeaderMap, etag: &str) -> bool {
    request_headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .map(str::trim)
                .any(|candidate| candidate == etag || candidate == "*")
        })
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::*;

    #[derive(RustEmbed)]
    #[folder = "tests/fixtures/web-dist/"]
    struct Fixture;

    #[derive(RustEmbed)]
    #[folder = "tests/fixtures/does-not-exist/"]
    #[allow_missing = true]
    struct Unbuilt;

    async fn send<Files: RustEmbed + 'static>(request: Request<Body>) -> Response {
        Router::new()
            .fallback(serve::<Files>)
            .oneshot(request)
            .await
            .unwrap()
    }

    async fn get(uri: &str) -> Response {
        send::<Fixture>(Request::get(uri).body(Body::empty()).unwrap()).await
    }

    async fn text(response: Response) -> String {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();

        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn test_root_serves_index_and_revalidates() {
        let response = get("/").await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html");
        assert_eq!(response.headers()[header::CACHE_CONTROL], REVALIDATE);
        assert!(text(response).await.contains("fixture index"));
    }

    #[tokio::test]
    async fn test_client_side_routes_serve_index() {
        for uri in [
            "/libraries",
            "/audits/dv-profile-5",
            "/media/5a1d3a2e?tab=raw",
        ] {
            let response = get(uri).await;

            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            assert!(text(response).await.contains("fixture index"), "{uri}");
        }
    }

    #[tokio::test]
    async fn test_fingerprinted_assets_are_cached_forever() {
        let response = get("/assets/app-abc123.js").await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/javascript");
        assert_eq!(response.headers()[header::CACHE_CONTROL], IMMUTABLE);
    }

    #[tokio::test]
    async fn test_missing_files_are_404_not_index() {
        for uri in ["/assets/app-old.js", "/robots.txt"] {
            assert_eq!(get(uri).await.status(), StatusCode::NOT_FOUND, "{uri}");
        }
    }

    #[tokio::test]
    async fn test_matching_etag_is_not_modified() {
        let etag = get("/").await.headers()[header::ETAG].clone();
        let request = Request::get("/")
            .header(header::IF_NONE_MATCH, etag)
            .body(Body::empty())
            .unwrap();

        let response = send::<Fixture>(request).await;

        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        assert!(text(response).await.is_empty());
    }

    #[tokio::test]
    async fn test_writes_are_not_allowed() {
        let request = Request::post("/libraries").body(Body::empty()).unwrap();

        let response = send::<Fixture>(request).await;

        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn test_unbuilt_web_app_explains_itself() {
        let response = send::<Unbuilt>(Request::get("/").body(Body::empty()).unwrap()).await;

        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(text(response).await.contains("just build-web"));
    }
}
