use axum::Json;
use axum::extract::State;
use serde::Serialize;

use crate::state::AppState;
use crate::{COMMIT, VERSION};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    version: &'static str,
    commit: &'static str,
    ffprobe_version: String,
}

/// `GET /api/health`: answers whenever the server is up, and says which build
/// it is and which ffprobe it uses.
pub async fn show(State(state): State<AppState>) -> Json<Health> {
    Json(Health {
        version: VERSION,
        commit: COMMIT,
        ffprobe_version: state.ffprobe.version().to_owned(),
    })
}
