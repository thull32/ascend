//! The first-month port of a FastAPI service: a global store, the auth check
//! and the timing repeated in each handler.
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use axum::body::Body;
use axum::extract::Path;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::routing::get;
use axum::{Json, Router};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use tower::ServiceExt;

static NOTES: LazyLock<Mutex<HashMap<u64, Vec<String>>>> = LazyLock::new(Default::default);

#[derive(Deserialize)]
struct NewNote {
    text: String,
}

#[derive(Serialize)]
struct Notes {
    order_id: u64,
    notes: Vec<String>,
}

fn user_from(headers: &HeaderMap) -> Option<String> {
    let value = headers.get("authorization")?.to_str().ok()?;
    let token = value.strip_prefix("Bearer ")?;
    (token == "alice-token").then(|| "alice".to_string())
}

async fn list_notes(
    headers: HeaderMap,
    Path(order_id): Path<u64>,
) -> Result<Json<Notes>, StatusCode> {
    let started = Instant::now();
    if user_from(&headers).is_none() {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let notes = NOTES.lock().unwrap().get(&order_id).cloned();
    println!("list_notes took {:?}", started.elapsed());
    let notes = notes.unwrap_or_default();
    Ok(Json(Notes { order_id, notes }))
}

async fn add_note(
    headers: HeaderMap,
    Path(order_id): Path<u64>,
    Json(note): Json<NewNote>,
) -> Result<StatusCode, StatusCode> {
    let started = Instant::now();
    let Some(user) = user_from(&headers) else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    let line = format!("{user}: {}", note.text);
    NOTES
        .lock()
        .unwrap()
        .entry(order_id)
        .or_default()
        .push(line);
    println!("add_note took {:?}", started.elapsed());
    Ok(StatusCode::CREATED)
}

async fn clear_notes(Path(order_id): Path<u64>) -> StatusCode {
    NOTES.lock().unwrap().remove(&order_id);
    StatusCode::NO_CONTENT
}

fn app() -> Router {
    Router::new().route(
        "/orders/{id}/notes",
        get(list_notes).post(add_note).delete(clear_notes),
    )
}

async fn send(method: &str, uri: &str, token: Option<&str>, body: &str) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        req = req.header("authorization", format!("Bearer {t}"));
    }
    if !body.is_empty() {
        req = req.header("content-type", "application/json");
    }
    let req = req.body(Body::from(body.to_string())).unwrap();
    let res = app().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let who = if token.is_some() {
        "alice"
    } else {
        "anonymous"
    };
    println!(
        "{method} {uri} as {who} -> {status} {}",
        String::from_utf8_lossy(&bytes)
    );
}

#[tokio::main]
async fn main() {
    send(
        "POST",
        "/orders/7/notes",
        Some("alice-token"),
        r#"{"text": "gift wrap"}"#,
    )
    .await;
    send("GET", "/orders/7/notes", None, "").await;
    send("DELETE", "/orders/7/notes", None, "").await;
    send("GET", "/orders/7/notes", Some("alice-token"), "").await;
}
