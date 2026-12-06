use axum::Json;
use serde::Serialize;

use crate::{COMMIT, VERSION};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    version: &'static str,
    commit: &'static str,
}

/// `GET /api/health`: answers whenever the server is up, and says which build
/// it is.
pub async fn show() -> Json<Health> {
    Json(Health {
        version: VERSION,
        commit: COMMIT,
    })
}
