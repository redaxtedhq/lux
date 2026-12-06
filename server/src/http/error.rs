//! The one error shape every API endpoint returns.
//!
//! ```json
//! { "code": "library_not_found", "message": "no library has this id", "fields": null }
//! ```
//!
//! - `code` is stable, and is what the web app branches on.
//! - `message` is for people: a lowercase clause that reads well after
//!   "Couldn't save the library: ".
//! - `fields` is `null`, except on `validation_failed`, where it maps each
//!   invalid field to a sentence to show next to its input.
//!
//! Variants are added here as endpoints need them.

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::libraries::SaveError;
use crate::validation::FieldErrors;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("no API route matches this path")]
    RouteNotFound,

    #[error("this API route doesn't accept the {0} method")]
    MethodNotAllowed(axum::http::Method),

    /// A request the web app should never send: a body that isn't the JSON
    /// the endpoint expects, or a malformed id in the path. The status is the
    /// one axum chose (400, 415 or 422).
    #[error("{message}")]
    InvalidRequest { status: StatusCode, message: String },

    #[error("no library has this id")]
    LibraryNotFound,

    /// Moving or removing a library while it's scanned.
    #[error("a scan of this library is running; wait for it to finish, or cancel it")]
    LibraryScanning,

    /// Scanning one library that's disabled.
    #[error("the library is disabled; enable it first")]
    LibraryDisabled,

    /// Scanning every enabled library when there are none.
    #[error("no library is enabled")]
    NoEnabledLibraries,

    #[error("no scan has this id")]
    ScanNotFound,

    /// Only one job runs at a time: starting one while a scan runs.
    #[error("a scan is running")]
    ScanRunning,

    /// Starting a job while the audits run.
    #[error("the audits are running")]
    AuditRunning,

    #[error("there's no audit by this name")]
    AuditNotFound,

    #[error("no audit run has this id")]
    AuditRunNotFound,

    #[error("no media file has this id")]
    MediaFileNotFound,

    /// The file's last probe failed, so there's no report to show.
    #[error("the file couldn't be probed, so there's no report")]
    ProbeNotFound,

    /// Making a backup while one is being made.
    #[error("a backup is being made; wait for it to finish")]
    BackupRunning,

    /// Starting a job while the server stops.
    #[error("the server is shutting down")]
    ShuttingDown,

    /// Cancelling a scan that has already finished.
    #[error("the scan has already finished")]
    ScanFinished,

    /// Well-formed values the user should correct.
    #[error("some fields are invalid")]
    ValidationFailed(FieldErrors),

    /// Details are logged where the failure happened, never sent to the client.
    /// The response's `x-request-id` header finds the log line.
    #[error("something went wrong on the server; its log has the details")]
    Internal,
}

impl ApiError {
    fn status(&self) -> StatusCode {
        match self {
            Self::RouteNotFound
            | Self::LibraryNotFound
            | Self::ScanNotFound
            | Self::AuditNotFound
            | Self::AuditRunNotFound
            | Self::MediaFileNotFound
            | Self::ProbeNotFound => StatusCode::NOT_FOUND,
            Self::MethodNotAllowed(_) => StatusCode::METHOD_NOT_ALLOWED,
            Self::LibraryScanning
            | Self::LibraryDisabled
            | Self::NoEnabledLibraries
            | Self::ScanRunning
            | Self::ScanFinished
            | Self::AuditRunning
            | Self::BackupRunning => StatusCode::CONFLICT,
            Self::InvalidRequest { status, .. } => *status,
            Self::ValidationFailed(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::ShuttingDown => StatusCode::SERVICE_UNAVAILABLE,
            Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::RouteNotFound => "route_not_found",
            Self::MethodNotAllowed(_) => "method_not_allowed",
            Self::InvalidRequest { .. } => "invalid_request",
            Self::LibraryNotFound => "library_not_found",
            Self::LibraryScanning => "library_scanning",
            Self::LibraryDisabled => "library_disabled",
            Self::NoEnabledLibraries => "no_enabled_libraries",
            Self::ScanNotFound => "scan_not_found",
            Self::ScanRunning => "scan_running",
            Self::ScanFinished => "scan_finished",
            Self::AuditRunning => "audit_running",
            Self::AuditNotFound => "audit_not_found",
            Self::AuditRunNotFound => "audit_run_not_found",
            Self::MediaFileNotFound => "media_file_not_found",
            Self::ProbeNotFound => "probe_not_found",
            Self::BackupRunning => "backup_running",
            Self::ShuttingDown => "shutting_down",
            Self::ValidationFailed(_) => "validation_failed",
            Self::Internal => "internal",
        }
    }
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    code: &'static str,
    message: String,
    fields: Option<&'a FieldErrors>,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let fields = match &self {
            Self::ValidationFailed(fields) => Some(fields),
            _ => None,
        };
        let body = ErrorBody {
            code: self.code(),
            message: self.to_string(),
            fields,
        };

        (self.status(), Json(body)).into_response()
    }
}

/// A database failure in a request handler. It's logged here, inside the
/// request's span, so the log line carries the request id.
impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        tracing::error!(%error, "database error");

        Self::Internal
    }
}

impl From<SaveError> for ApiError {
    fn from(error: SaveError) -> Self {
        match error {
            SaveError::NotFound => Self::LibraryNotFound,
            SaveError::Invalid(fields) => Self::ValidationFailed(fields),
            SaveError::Scanning => Self::LibraryScanning,
            SaveError::Database(error) => error.into(),
        }
    }
}

/// A page the web app never asks for.
impl From<crate::pagination::PageRequestError> for ApiError {
    fn from(error: crate::pagination::PageRequestError) -> Self {
        Self::InvalidRequest {
            status: StatusCode::BAD_REQUEST,
            message: error.to_string(),
        }
    }
}

impl From<crate::preferences::SaveError> for ApiError {
    fn from(error: crate::preferences::SaveError) -> Self {
        match error {
            crate::preferences::SaveError::Invalid(fields) => Self::ValidationFailed(fields),
            crate::preferences::SaveError::Database(error) => error.into(),
        }
    }
}

impl From<JsonRejection> for ApiError {
    fn from(rejection: JsonRejection) -> Self {
        Self::InvalidRequest {
            status: rejection.status(),
            message: rejection.body_text(),
        }
    }
}

impl From<QueryRejection> for ApiError {
    fn from(rejection: QueryRejection) -> Self {
        Self::InvalidRequest {
            status: rejection.status(),
            message: rejection.body_text(),
        }
    }
}

impl From<PathRejection> for ApiError {
    fn from(rejection: PathRejection) -> Self {
        Self::InvalidRequest {
            status: rejection.status(),
            message: rejection.body_text(),
        }
    }
}
