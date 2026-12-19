//! The daily goal (see `ascend_core::services::daily`).
//!
//! `GET /daily` is today's plan with the streak, calendar and badges;
//! `POST /daily/beat` counts a minute of active study; `GET /daily/review`
//! is what is left of today's text review and `POST /daily/review/answer`
//! grades one question of it.
use ascend_core::services::daily::{Beat, Daily, ReviewAnswer, ReviewSession};
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::error::ApiResult;
use crate::extractors::{AppJson, CurrentUser};
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/daily", get(overview))
        .route("/daily/beat", post(beat))
        .route("/daily/review", get(review))
        .route("/daily/review/answer", post(answer))
}

async fn overview(State(state): State<AppState>, CurrentUser(user): CurrentUser) -> ApiResult<Json<Daily>> {
    let (progress, enrolled) = tokio::try_join!(state.progress.summary(user.id), state.electives.enrolled(user.id))?;
    let roadmap = state.roadmap.build_for(Some(&progress), &enrolled, f32::from(user.weekly_hours));
    let daily = state.daily.overview(
        user.id,
        user.daily_minutes,
        &progress,
        roadmap.next_lesson,
        roadmap.electives,
        user.weekly_hours,
        roadmap.remaining_hours,
    );
    Ok(Json(daily.await?))
}

async fn beat(State(state): State<AppState>, CurrentUser(user): CurrentUser) -> ApiResult<Json<Beat>> {
    Ok(Json(state.daily.beat(user.id).await?))
}

async fn review(State(state): State<AppState>, CurrentUser(user): CurrentUser) -> ApiResult<Json<ReviewSession>> {
    Ok(Json(state.daily.review(user.id).await?))
}

#[derive(Deserialize)]
struct AnswerBody {
    question: String,
    chosen: usize,
}

async fn answer(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    AppJson(body): AppJson<AnswerBody>,
) -> ApiResult<Json<ReviewAnswer>> {
    Ok(Json(state.daily.answer(user.id, &body.question, body.chosen).await?))
}
