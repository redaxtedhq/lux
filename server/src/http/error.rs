//! The one error shape every API endpoint returns.
//!
//! ```json
//! { "code": "route_not_found", "message": "no API route matches this path" }
//! ```
//!
//! `code` is stable and meant for the web app to branch on; `message` is for
//! humans. Variants are added here as endpoints need them.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("no API route matches this path")]
    RouteNotFound,

    /// Details are logged where the failure happened, never sent to the client.
    /// The response's `x-request-id` header finds the log line.
    #[error("something went wrong on the server; its log has the details")]
    Internal,
}

impl ApiError {
    fn status(&self) -> StatusCode {
        match self {
            Self::RouteNotFound => StatusCode::NOT_FOUND,
            Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::RouteNotFound => "route_not_found",
            Self::Internal => "internal",
        }
    }
}

#[derive(Serialize)]
struct ErrorBody {
    code: &'static str,
    message: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            code: self.code(),
            message: self.to_string(),
        };

        (self.status(), Json(body)).into_response()
    }
}
