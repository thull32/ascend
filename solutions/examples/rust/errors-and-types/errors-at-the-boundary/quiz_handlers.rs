//! Quiz: two versions of one handler.
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Json, Router, routing::get};
use serde::Serialize;

#[derive(Serialize)]
pub struct Book {
    id: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("book {0} not found")]
    NotFound(u64),
    #[error("catalogue unavailable")]
    Catalogue,
}

pub struct Library;

impl Library {
    pub fn book(&self, id: u64) -> Result<Book, LibraryError> {
        match id {
            1 => Ok(Book { id }),
            2 => Err(LibraryError::Catalogue),
            _ => Err(LibraryError::NotFound(id)),
        }
    }
}

fn library() -> Library {
    Library
}

pub struct ApiError(LibraryError);

impl From<LibraryError> for ApiError {
    fn from(e: LibraryError) -> Self {
        ApiError(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match self.0 {
            LibraryError::NotFound(_) => StatusCode::NOT_FOUND,
            LibraryError::Catalogue => StatusCode::INTERNAL_SERVER_ERROR,
        };
        status.into_response()
    }
}

// A
async fn get_book_a(Path(id): Path<u64>) -> Response {
    match library().book(id) {
        Ok(b) => Json(b).into_response(),
        Err(LibraryError::NotFound(_)) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => {
            tracing::error!("{e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
// B
async fn get_book_b(Path(id): Path<u64>) -> Result<Json<Book>, ApiError> {
    Ok(Json(library().book(id)?))
}

fn main() {
    let _app: Router = Router::new()
        .route("/a/{id}", get(get_book_a))
        .route("/b/{id}", get(get_book_b));
}
