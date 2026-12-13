//! Enrolling in and leaving elective tracks (`services/electives.rs`).
use axum::extract::{Path, State};
use axum::routing::put;
use axum::{Json, Router};
use serde::Deserialize;

use crate::error::ApiResult;
use crate::extractors::{AppJson, CurrentUser};
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/electives/{track}", put(set_enrolled))
}

#[derive(Deserialize)]
struct EnrolBody {
    enrolled: bool,
}

/// Idempotent either way; 404 for a track that is not an elective.
async fn set_enrolled(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(track): Path<String>,
    AppJson(body): AppJson<EnrolBody>,
) -> ApiResult<Json<serde_json::Value>> {
    state.electives.set_enrolled(user.id, &track, body.enrolled).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}
