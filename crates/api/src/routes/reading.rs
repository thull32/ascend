//! Reading position (see `ascend_core::services::reading`).
//!
//! `PUT /progress/lessons/{track}/{module}/{lesson}/position` with
//! `{"heading": "<id>"}` reports that the learner scrolled past a section
//! heading of the lesson; the furthest one is kept. The position itself is
//! read back with the rest of the progress (`GET /progress`, `positions`).
use ascend_core::services::progress::ReadingPosition;
use axum::extract::{Path, State};
use axum::routing::put;
use axum::{Json, Router};
use serde::Deserialize;

use crate::error::ApiResult;
use crate::extractors::{AppJson, CurrentUser};
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/progress/lessons/{track}/{module}/{lesson}/position", put(set_position))
}

#[derive(Deserialize)]
struct PositionBody {
    /// The id of a level-2 heading of the lesson.
    heading: String,
}

/// The learner scrolled past a section heading; see
/// `ProgressService::advance_position`.
async fn set_position(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((t, m, l)): Path<(String, String, String)>,
    AppJson(body): AppJson<PositionBody>,
) -> ApiResult<Json<ReadingPosition>> {
    Ok(Json(state.progress.advance_position(user.id, &format!("{t}/{m}/{l}"), &body.heading).await?))
}
