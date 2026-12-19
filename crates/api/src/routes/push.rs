//! Push notifications on a learner's devices (see
//! `ascend_core::services::push`).
//!
//! `GET /push/key` is the key a browser subscribes with (503 when push is not
//! set up); `GET /push/subscriptions` lists the endpoints stored for the
//! learner, so a browser can tell whether its own is one of them;
//! `POST /push/subscriptions` saves a browser's subscription;
//! `DELETE /push/subscriptions` forgets one by endpoint; `POST /push/test`
//! sends a test notification to every device of the learner.
use std::time::Duration;

use ascend_core::services::push::{Delivery, NewSubscription, Notification, Sent};
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use crate::error::ApiResult;
use crate::extractors::{AppJson, CurrentUser};
use crate::middleware::rate_limit::PUSH_TESTS_PER_ACCOUNT;
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/push/key", get(key))
        .route("/push/subscriptions", get(list).post(save).delete(remove))
        .route("/push/test", post(test))
}

async fn key(State(state): State<AppState>, CurrentUser(_): CurrentUser) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(json!({ "public_key": state.push.public_key()? })))
}

async fn list(State(state): State<AppState>, CurrentUser(user): CurrentUser) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(json!({ "endpoints": state.push.endpoints(user.id).await? })))
}

async fn save(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    AppJson(sub): AppJson<NewSubscription>,
) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(json!({ "devices": state.push.subscribe(user.id, sub).await? })))
}

#[derive(Deserialize)]
struct RemoveBody {
    endpoint: String,
}

async fn remove(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    AppJson(body): AppJson<RemoveBody>,
) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(json!({ "removed": state.push.unsubscribe(user.id, &body.endpoint).await? })))
}

async fn test(State(state): State<AppState>, CurrentUser(user): CurrentUser) -> ApiResult<Response> {
    state.push.public_key()?;
    if let Some(throttled) = state.limiter.charge(&format!("push:{}", user.id), PUSH_TESTS_PER_ACCOUNT).await {
        return Ok(throttled);
    }
    let message = Notification {
        title: "Notifications are on".into(),
        body: "This is how your daily reminder will arrive on this device.".into(),
        tag: "test".into(),
        url: format!("{}/profile", state.config.public_origin.trim_end_matches('/')),
    };
    // Worth delivering only while the learner is looking for it.
    let how = Delivery { ttl: Duration::from_secs(300), topic: None };
    let sent: Sent = state.push.send(user.id, &message, how).await?;
    Ok(Json(sent).into_response())
}
