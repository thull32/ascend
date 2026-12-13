use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::{FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{StatusCode, header};
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize)]
pub struct Note {
    pub id: u64,
    pub text: String,
}

#[derive(Deserialize)]
pub struct NewNote {
    pub text: String,
}

struct Stored {
    owner: String,
    note: Note,
}

/// Everything the handlers share. Each `app()` gets its own, so two routers
/// (or two tests in one process) never see each other's notes.
#[derive(Clone)]
struct AppState {
    notes: Arc<Mutex<Vec<Stored>>>,
    next_id: Arc<AtomicU64>,
}

/// The authenticated caller. A handler that takes one cannot run without it.
struct CurrentUser(String);

impl<S: Send + Sync> FromRequestParts<S> for CurrentUser {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "));
        match token {
            Some("alice-token") => Ok(CurrentUser("alice".to_owned())),
            Some("bob-token") => Ok(CurrentUser("bob".to_owned())),
            _ => Err(StatusCode::UNAUTHORIZED),
        }
    }
}

async fn list_notes(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> Json<Vec<Note>> {
    let notes = state.notes.lock().unwrap();
    let mine = notes
        .iter()
        .filter(|s| s.owner == user)
        .map(|s| s.note.clone())
        .collect();
    Json(mine)
}

async fn add_note(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Json(new): Json<NewNote>,
) -> (StatusCode, Json<Note>) {
    let note = Note {
        id: state.next_id.fetch_add(1, Ordering::Relaxed),
        text: new.text,
    };
    state.notes.lock().unwrap().push(Stored {
        owner: user,
        note: note.clone(),
    });
    (StatusCode::CREATED, Json(note))
}

async fn delete_note(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<u64>,
) -> StatusCode {
    let mut notes = state.notes.lock().unwrap();
    let before = notes.len();
    notes.retain(|s| !(s.note.id == id && s.owner == user));
    if notes.len() < before {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

/// A fresh notes service with no notes.
pub fn app() -> Router {
    let state = AppState {
        notes: Arc::new(Mutex::new(Vec::new())),
        next_id: Arc::new(AtomicU64::new(1)),
    };
    Router::new()
        .route("/notes", get(list_notes).post(add_note))
        .route("/notes/{id}", delete(delete_note))
        .with_state(state)
}
