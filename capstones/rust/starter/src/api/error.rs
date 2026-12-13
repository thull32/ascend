//! The one place where errors become HTTP responses.

use axum::response::{IntoResponse, Response};

use crate::Error;

/// Everything a handler can answer with instead of success: the library's
/// [`Error`], and what only the HTTP layer can go wrong with. Add what you
/// need (a path id that is not a UUID, a body that is not JSON, ...).
#[derive(Debug, thiserror::Error)]
pub(super) enum ApiError {
    /// An error of the job rules or the store.
    #[error(transparent)]
    Job(#[from] Error),
    #[error("no such route")]
    NoRoute,
    #[error("method not allowed on this path; see the Allow header")]
    MethodNotAllowed,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        todo!(
            "milestone 2: the status and code from SPEC.md's error table, a message (fixed text for a 500), \
             and the detail of a 5xx passed on to be logged once"
        )
    }
}
