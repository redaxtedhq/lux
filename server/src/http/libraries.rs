//! `/api/libraries`: list, add, show, edit and remove libraries.

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;

use super::ApiError;
use super::extract::{Json, Path};
use crate::ids::LibraryId;
use crate::libraries::{self, Library, LibraryFields};
use crate::state::AppState;
use crate::timestamp::Timestamp;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/libraries", get(list).post(create))
        .route("/libraries/{id}", get(show).put(update).delete(remove))
}

/// `GET /api/libraries`: every library, ordered by name. Not a page: there
/// are only ever a handful.
async fn list(State(state): State<AppState>) -> Result<Json<Vec<Library>>, ApiError> {
    Ok(Json(libraries::list(&state.db).await?))
}

/// `POST /api/libraries`: 201 with the new library.
async fn create(
    State(state): State<AppState>,
    Json(fields): Json<LibraryFields>,
) -> Result<impl IntoResponse, ApiError> {
    let library = libraries::add(&state.db, &fields, Timestamp::now()).await?;
    let location = format!("/api/libraries/{}", library.id);

    Ok((
        StatusCode::CREATED,
        [(header::LOCATION, location)],
        Json(library),
    ))
}

/// `GET /api/libraries/{id}`
async fn show(
    State(state): State<AppState>,
    Path(id): Path<LibraryId>,
) -> Result<Json<Library>, ApiError> {
    libraries::find(&state.db, id)
        .await?
        .map(Json)
        .ok_or(ApiError::LibraryNotFound)
}

/// `PUT /api/libraries/{id}`: replaces the library's fields; the body is the
/// same as for adding one.
async fn update(
    State(state): State<AppState>,
    Path(id): Path<LibraryId>,
    Json(fields): Json<LibraryFields>,
) -> Result<Json<Library>, ApiError> {
    Ok(Json(
        libraries::edit(&state.db, id, &fields, Timestamp::now()).await?,
    ))
}

/// `DELETE /api/libraries/{id}`: 204. Its media files go with it; the files
/// on disk are never touched.
async fn remove(
    State(state): State<AppState>,
    Path(id): Path<LibraryId>,
) -> Result<StatusCode, ApiError> {
    if libraries::delete(&state.db, id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::LibraryNotFound)
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use axum::response::Response;
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tempfile::TempDir;
    use tower::ServiceExt;

    use crate::http::router;
    use crate::state::AppState;

    /// The server, plus a directory with `movies` and `tv` in it for libraries
    /// to point at.
    struct Harness {
        app: axum::Router,
        media: TempDir,
    }

    impl Harness {
        async fn new() -> Self {
            let media = tempfile::tempdir().unwrap();
            std::fs::create_dir(media.path().join("movies")).unwrap();
            std::fs::create_dir(media.path().join("tv")).unwrap();

            Self {
                app: router(AppState::for_tests().await),
                media,
            }
        }

        fn path(&self, name: &str) -> String {
            self.media.path().join(name).to_str().unwrap().to_owned()
        }

        async fn send(&self, request: Request<Body>) -> (Response, Value) {
            let response = self.app.clone().oneshot(request).await.unwrap();
            let (parts, body) = response.into_parts();
            let bytes = body.collect().await.unwrap().to_bytes();
            let json = if bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&bytes).expect("body should be JSON")
            };

            (Response::from_parts(parts, Body::empty()), json)
        }

        async fn get(&self, uri: &str) -> (Response, Value) {
            self.send(Request::get(uri).body(Body::empty()).unwrap())
                .await
        }

        async fn delete(&self, uri: &str) -> (Response, Value) {
            self.send(Request::delete(uri).body(Body::empty()).unwrap())
                .await
        }

        async fn post(&self, uri: &str, body: Value) -> (Response, Value) {
            self.send(json_request("POST", uri, &body)).await
        }

        async fn put(&self, uri: &str, body: Value) -> (Response, Value) {
            self.send(json_request("PUT", uri, &body)).await
        }

        /// Adds a library, which must succeed, and returns its body.
        async fn add(&self, name: &str, dir: &str) -> Value {
            let (response, body) = self
                .post(
                    "/api/libraries",
                    json!({ "name": name, "path": self.path(dir), "isEnabled": true }),
                )
                .await;
            assert_eq!(response.status(), 201, "{body}");

            body
        }
    }

    fn json_request(method: &str, uri: &str, body: &Value) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn test_add_then_list_and_show() {
        let harness = Harness::new().await;

        let (response, body) = harness.get("/api/libraries").await;
        assert_eq!(response.status(), 200);
        assert_eq!(body, json!([]));

        let (response, created) = harness
            .post(
                "/api/libraries",
                json!({
                    "name": "  Movies ",
                    "path": format!("{}/", harness.path("movies")),
                    "isEnabled": true,
                }),
            )
            .await;
        assert_eq!(response.status(), 201, "{created}");

        let id = created["id"].as_str().unwrap();
        assert_eq!(
            response.headers()["location"],
            format!("/api/libraries/{id}").as_str()
        );
        // Saved normalized.
        assert_eq!(created["name"], "Movies");
        assert_eq!(created["path"], harness.path("movies"));
        assert_eq!(created["isEnabled"], true);
        assert_eq!(created["lastScannedAt"], Value::Null);
        assert_eq!(created["createdAt"], created["updatedAt"]);

        harness.add("Anime", "tv").await;

        let (_, listed) = harness.get("/api/libraries").await;
        let names: Vec<&str> = listed
            .as_array()
            .unwrap()
            .iter()
            .map(|library| library["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Anime", "Movies"]);

        let (response, shown) = harness.get(&format!("/api/libraries/{id}")).await;
        assert_eq!(response.status(), 200);
        assert_eq!(shown, created);
    }

    #[tokio::test]
    async fn test_invalid_fields_are_reported_together() {
        let harness = Harness::new().await;

        let (response, body) = harness
            .post(
                "/api/libraries",
                json!({ "name": " ", "path": "movies", "isEnabled": true }),
            )
            .await;

        assert_eq!(response.status(), 422);
        assert_eq!(body["code"], "validation_failed");
        assert!(body["fields"]["name"].is_string(), "{body}");
        assert!(body["fields"]["path"].is_string(), "{body}");
    }

    #[tokio::test]
    async fn test_conflicting_names_and_paths_are_field_errors() {
        let harness = Harness::new().await;
        harness.add("Movies", "movies").await;

        let (response, body) = harness
            .post(
                "/api/libraries",
                json!({ "name": "MOVIES", "path": harness.path(""), "isEnabled": true }),
            )
            .await;

        assert_eq!(response.status(), 422);
        let fields = body["fields"].as_object().unwrap();
        assert!(fields["name"].as_str().unwrap().contains("“Movies”"));
        assert!(
            fields["path"]
                .as_str()
                .unwrap()
                .contains("inside this directory")
        );
    }

    #[tokio::test]
    async fn test_an_enabled_library_needs_its_directory() {
        let harness = Harness::new().await;
        let missing = harness.path("music");

        let (response, body) = harness
            .post(
                "/api/libraries",
                json!({ "name": "Music", "path": missing, "isEnabled": true }),
            )
            .await;
        assert_eq!(response.status(), 422);
        assert!(body["fields"]["path"].is_string(), "{body}");

        let (response, body) = harness
            .post(
                "/api/libraries",
                json!({ "name": "Music", "path": missing, "isEnabled": false }),
            )
            .await;
        assert_eq!(response.status(), 201, "{body}");
    }

    #[tokio::test]
    async fn test_update() {
        let harness = Harness::new().await;
        let created = harness.add("Movies", "movies").await;
        let uri = format!("/api/libraries/{}", created["id"].as_str().unwrap());

        let (response, updated) = harness
            .put(
                &uri,
                json!({ "name": "Films", "path": harness.path("movies"), "isEnabled": false }),
            )
            .await;

        assert_eq!(response.status(), 200, "{updated}");
        assert_eq!(updated["id"], created["id"]);
        assert_eq!(updated["name"], "Films");
        assert_eq!(updated["isEnabled"], false);
        assert_eq!(updated["createdAt"], created["createdAt"]);

        let (_, shown) = harness.get(&uri).await;
        assert_eq!(shown, updated);
    }

    #[tokio::test]
    async fn test_update_validates_like_add() {
        let harness = Harness::new().await;
        harness.add("Movies", "movies").await;
        let tv = harness.add("TV", "tv").await;
        let uri = format!("/api/libraries/{}", tv["id"].as_str().unwrap());

        let (response, body) = harness
            .put(
                &uri,
                json!({ "name": "movies", "path": harness.path("movies"), "isEnabled": true }),
            )
            .await;

        assert_eq!(response.status(), 422);
        assert!(body["fields"]["name"].is_string(), "{body}");
        assert!(body["fields"]["path"].is_string(), "{body}");
    }

    #[tokio::test]
    async fn test_remove() {
        let harness = Harness::new().await;
        let created = harness.add("Movies", "movies").await;
        let uri = format!("/api/libraries/{}", created["id"].as_str().unwrap());

        let (response, body) = harness.delete(&uri).await;
        assert_eq!(response.status(), 204);
        assert_eq!(body, Value::Null);

        let (response, body) = harness.delete(&uri).await;
        assert_eq!(response.status(), 404);
        assert_eq!(body["code"], "library_not_found");
    }

    #[tokio::test]
    async fn test_unknown_libraries_are_404s() {
        let harness = Harness::new().await;
        let uri = format!("/api/libraries/{}", crate::ids::LibraryId::generate());
        let fields = json!({ "name": "Movies", "path": harness.path("movies"), "isEnabled": true });

        let (get, get_body) = harness.get(&uri).await;
        let (put, put_body) = harness.put(&uri, fields).await;

        for (response, body) in [(get, get_body), (put, put_body)] {
            assert_eq!(response.status(), 404);
            assert_eq!(body["code"], "library_not_found");
            assert_eq!(body["fields"], Value::Null);
        }
    }

    #[tokio::test]
    async fn test_bad_requests_get_the_error_body() {
        let harness = Harness::new().await;

        let malformed = Request::post("/api/libraries")
            .header("content-type", "application/json")
            .body(Body::from("{"))
            .unwrap();
        let untyped = Request::post("/api/libraries")
            .body(Body::from("{}"))
            .unwrap();
        let cases = [
            (harness.send(malformed).await, 400),
            (harness.send(untyped).await, 415),
            (
                harness
                    .post("/api/libraries", json!({ "name": "Movies" }))
                    .await,
                422,
            ),
            (
                harness
                    .post(
                        "/api/libraries",
                        json!({ "name": "M", "path": "/m", "isEnabled": true, "extra": 1 }),
                    )
                    .await,
                422,
            ),
            (harness.get("/api/libraries/not-an-id").await, 400),
        ];

        for ((response, body), status) in cases {
            assert_eq!(response.status(), status, "{body}");
            assert_eq!(body["code"], "invalid_request", "{body}");
            assert!(body["message"].is_string(), "{body}");
        }
    }

    #[tokio::test]
    async fn test_wrong_methods_get_the_error_body() {
        let harness = Harness::new().await;

        let (response, body) = harness
            .send(
                Request::patch("/api/libraries")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;

        assert_eq!(response.status(), 405);
        assert_eq!(body["code"], "method_not_allowed");
    }
}
