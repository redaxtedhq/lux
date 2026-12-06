use axum::extract::State;
use serde::Serialize;

use super::extract::Json;
use crate::state::AppState;
use crate::{COMMIT, VERSION};

/// Which build is running, and which ffprobe it uses.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub version: String,
    pub commit: String,
    pub ffprobe_version: String,
}

/// `GET /api/health`: answers whenever the server is up, and says which build
/// it is and which ffprobe it uses.
pub async fn show(State(state): State<AppState>) -> Json<Health> {
    Json(Health {
        version: VERSION.to_owned(),
        commit: COMMIT.to_owned(),
        ffprobe_version: state.ffprobe.version().to_owned(),
    })
}
