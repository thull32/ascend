use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Book {
    pub id: u64,
    pub title: String,
    pub on_loan_to: Option<u64>,
}

/// The library's domain error. It belongs to the domain: leave it as it is.
#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("book {0} not found")]
    BookNotFound(u64),
    #[error("member {0} not found")]
    MemberNotFound(u64),
    #[error("book {0} is already on loan")]
    AlreadyOnLoan(u64),
    #[error("book {0} is not on loan")]
    NotOnLoan(u64),
    #[error("loan ledger write failed: {0}")]
    Ledger(String),
}

/// The domain service. Leave it as it is.
pub struct Library {
    books: Mutex<HashMap<u64, Book>>,
    members: Vec<u64>,
    ledger_error: Option<String>,
}

impl Library {
    pub fn new(books: Vec<Book>, members: Vec<u64>, ledger_error: Option<String>) -> Self {
        let books = books.into_iter().map(|b| (b.id, b)).collect();
        Library {
            books: Mutex::new(books),
            members,
            ledger_error,
        }
    }

    pub fn book(&self, id: u64) -> Result<Book, LibraryError> {
        let books = self
            .books
            .lock()
            .expect("no code panics while holding the lock");
        books
            .get(&id)
            .cloned()
            .ok_or(LibraryError::BookNotFound(id))
    }

    pub fn lend(&self, id: u64, member: u64) -> Result<Book, LibraryError> {
        let mut books = self
            .books
            .lock()
            .expect("no code panics while holding the lock");
        let book = books.get_mut(&id).ok_or(LibraryError::BookNotFound(id))?;
        if !self.members.contains(&member) {
            return Err(LibraryError::MemberNotFound(member));
        }
        if book.on_loan_to.is_some() {
            return Err(LibraryError::AlreadyOnLoan(id));
        }
        if let Some(detail) = &self.ledger_error {
            return Err(LibraryError::Ledger(detail.clone()));
        }
        book.on_loan_to = Some(member);
        Ok(book.clone())
    }

    pub fn give_back(&self, id: u64) -> Result<Book, LibraryError> {
        let mut books = self
            .books
            .lock()
            .expect("no code panics while holding the lock");
        let book = books.get_mut(&id).ok_or(LibraryError::BookNotFound(id))?;
        if book.on_loan_to.is_none() {
            return Err(LibraryError::NotOnLoan(id));
        }
        if let Some(detail) = &self.ledger_error {
            return Err(LibraryError::Ledger(detail.clone()));
        }
        book.on_loan_to = None;
        Ok(book.clone())
    }
}

/// The HTTP face of `LibraryError`: the one place a status is chosen.
#[derive(Debug)]
pub struct ApiError(LibraryError);

impl From<LibraryError> for ApiError {
    fn from(e: LibraryError) -> Self {
        ApiError(e)
    }
}

#[derive(Serialize)]
struct ErrorBody {
    code: &'static str,
    message: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let e = self.0;
        let (status, code) = match &e {
            LibraryError::BookNotFound(_) | LibraryError::MemberNotFound(_) => {
                (StatusCode::NOT_FOUND, "not_found")
            }
            LibraryError::AlreadyOnLoan(_) => (StatusCode::CONFLICT, "already_on_loan"),
            LibraryError::NotOnLoan(_) => (StatusCode::CONFLICT, "not_on_loan"),
            LibraryError::Ledger(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        };
        let message = if status.is_server_error() {
            "internal error".to_string()
        } else {
            e.to_string()
        };
        (status, Json(ErrorBody { code, message })).into_response()
    }
}

async fn get_book(
    State(lib): State<Arc<Library>>,
    Path(id): Path<u64>,
) -> Result<Json<Book>, ApiError> {
    Ok(Json(lib.book(id)?))
}

async fn lend(
    State(lib): State<Arc<Library>>,
    Path((id, member)): Path<(u64, u64)>,
) -> Result<Json<Book>, ApiError> {
    Ok(Json(lib.lend(id, member)?))
}

async fn give_back(
    State(lib): State<Arc<Library>>,
    Path(id): Path<u64>,
) -> Result<Json<Book>, ApiError> {
    Ok(Json(lib.give_back(id)?))
}

pub fn app(lib: Library) -> Router {
    Router::new()
        .route("/books/{id}", get(get_book))
        .route("/books/{id}/lend/{member}", post(lend))
        .route("/books/{id}/return", post(give_back))
        .with_state(Arc::new(lib))
}
