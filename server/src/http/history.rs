//! `GET /api/history`: the scans and audit runs, newest first.

use axum::Router;
use axum::extract::State;
use axum::routing::get;

use super::ApiError;
use super::extract::{Json, Query};
use crate::history::{self, HistoryEntry};
use crate::pagination::{Page, PageRequest};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/history", get(list))
}

/// `GET /api/history?page&pageSize`
async fn list(
    State(state): State<AppState>,
    Query(page): Query<PageRequest>,
) -> Result<Json<Page<HistoryEntry>>, ApiError> {
    let page = page.check()?;

    Ok(Json(history::list(&state.db, &state.jobs, page).await?))
}
