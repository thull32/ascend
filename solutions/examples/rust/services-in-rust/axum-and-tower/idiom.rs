//! The same service as an experienced axum engineer writes it: state passed
//! in, authentication as an extractor, timing as middleware.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::body::Body;
use axum::extract::{FromRequestParts, Path, Request, State};
use axum::http::request::Parts;
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use tower::ServiceExt;

#[derive(Clone, Default)]
pub struct AppState {
    notes: Arc<Mutex<HashMap<u64, Vec<String>>>>,
}

/// A handler that takes this argument cannot run for an anonymous request.
pub struct CurrentUser(String);

impl<S: Send + Sync> FromRequestParts<S> for CurrentUser {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "));
        match token {
            Some("alice-token") => Ok(CurrentUser("alice".into())),
            _ => Err(StatusCode::UNAUTHORIZED),
        }
    }
}

async fn timing(req: Request, next: Next) -> Response {
    let (method, path) = (req.method().clone(), req.uri().path().to_owned());
    let started = Instant::now();
    let res = next.run(req).await;
    let status = res.status().as_u16();
    println!("{method} {path} -> {status} in {:?}", started.elapsed());
    res
}

#[derive(Deserialize)]
struct NewNote {
    text: String,
}

#[derive(Serialize)]
struct Notes {
    order_id: u64,
    notes: Vec<String>,
}

async fn list_notes(
    State(state): State<AppState>,
    _user: CurrentUser,
    Path(order_id): Path<u64>,
) -> Json<Notes> {
    let notes = state.notes.lock().unwrap().get(&order_id).cloned();
    let notes = notes.unwrap_or_default();
    Json(Notes { order_id, notes })
}

async fn add_note(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(order_id): Path<u64>,
    Json(note): Json<NewNote>,
) -> StatusCode {
    let line = format!("{user}: {}", note.text);
    let mut notes = state.notes.lock().unwrap();
    notes.entry(order_id).or_default().push(line);
    StatusCode::CREATED
}

async fn clear_notes(
    State(state): State<AppState>,
    _user: CurrentUser,
    Path(order_id): Path<u64>,
) -> StatusCode {
    state.notes.lock().unwrap().remove(&order_id);
    StatusCode::NO_CONTENT
}

pub fn app(state: AppState) -> Router {
    Router::new()
        .route(
            "/orders/{id}/notes",
            get(list_notes).post(add_note).delete(clear_notes),
        )
        .layer(middleware::from_fn(timing))
        .with_state(state)
}

async fn send(app: &Router, method: &str, uri: &str, token: Option<&str>, body: &str) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        req = req.header("authorization", format!("Bearer {t}"));
    }
    if !body.is_empty() {
        req = req.header("content-type", "application/json");
    }
    let req = req.body(Body::from(body.to_string())).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    if !bytes.is_empty() {
        println!("  body: {}", String::from_utf8_lossy(&bytes));
    }
}

#[tokio::main]
async fn main() {
    let app = app(AppState::default());
    let alice = Some("alice-token");
    send(
        &app,
        "POST",
        "/orders/7/notes",
        alice,
        r#"{"text": "gift wrap"}"#,
    )
    .await;
    send(&app, "GET", "/orders/7/notes", None, "").await;
    send(&app, "DELETE", "/orders/7/notes", None, "").await;
    send(&app, "GET", "/orders/7/notes", alice, "").await;
}
