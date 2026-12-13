//! The one place where errors become HTTP responses.

use std::any::Any;

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::Error;
use crate::error::chain;

/// Everything a handler can answer with instead of success: the library's
/// [`Error`], and what only the HTTP layer can go wrong with.
#[derive(Debug, thiserror::Error)]
pub(super) enum ApiError {
    /// An error of the job rules or the store.
    #[error(transparent)]
    Job(#[from] Error),
    /// A path's `{id}` that is not a UUID, so names no job.
    #[error("job {0:?} not found")]
    NoSuchJob(String),
    #[error("no such route")]
    NoRoute,
    #[error("method not allowed on this path; see the Allow header")]
    MethodNotAllowed,
    #[error("the body must be declared as application/json")]
    UnsupportedMediaType,
    #[error("the body must be at most 64 KiB")]
    PayloadTooLarge,
    #[error("the server is shutting down")]
    ShuttingDown,
    #[error("the database is not ready")]
    NotReady(#[source] Error),
    #[error("encoding the metrics failed")]
    Metrics(#[from] prometheus::Error),
    #[error("a handler panicked: {0}")]
    Panicked(String),
}

impl From<PathRejection> for ApiError {
    fn from(rejection: PathRejection) -> Self {
        ApiError::Job(Error::invalid("path", rejection.body_text()))
    }
}

/// The detail of a failed request, for the log. The response carries it to
/// the `observe` middleware, which logs it once, with the request's id; the
/// client never sees it.
#[derive(Debug, Clone)]
pub(super) struct Report(pub(super) String);

#[derive(Serialize)]
struct Body<'a> {
    error: Detail<'a>,
}

#[derive(Serialize)]
struct Detail<'a> {
    code: &'a str,
    message: &'a str,
}

/// The message of every 500: fixed, so that nothing internal leaks.
const INTERNAL: &str = "internal error";

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        use StatusCode as S;

        let (status, code) = match &self {
            ApiError::Job(e) => match e {
                Error::Invalid { .. } => (S::BAD_REQUEST, "invalid_request"),
                Error::NotFound(_) => (S::NOT_FOUND, "not_found"),
                Error::NotCancellable { .. } => (S::CONFLICT, "not_cancellable"),
                Error::LeaseLost { .. } => (S::CONFLICT, "lease_lost"),
                Error::IdempotencyConflict { .. } => (S::CONFLICT, "idempotency_conflict"),
                Error::Unavailable(_) => (S::SERVICE_UNAVAILABLE, "unavailable"),
                Error::Internal(_) => (S::INTERNAL_SERVER_ERROR, "internal"),
            },
            ApiError::NoSuchJob(_) | ApiError::NoRoute => (S::NOT_FOUND, "not_found"),
            ApiError::MethodNotAllowed => (S::METHOD_NOT_ALLOWED, "method_not_allowed"),
            ApiError::UnsupportedMediaType => (S::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type"),
            ApiError::PayloadTooLarge => (S::PAYLOAD_TOO_LARGE, "payload_too_large"),
            ApiError::ShuttingDown | ApiError::NotReady(_) => {
                (S::SERVICE_UNAVAILABLE, "unavailable")
            }
            ApiError::Metrics(_) | ApiError::Panicked(_) => (S::INTERNAL_SERVER_ERROR, "internal"),
        };
        // A client's error is explained to the client. A 500 gets fixed text
        // (the 503s' own texts are fixed too), and its detail goes to the log.
        let message = if status == S::INTERNAL_SERVER_ERROR {
            INTERNAL.to_owned()
        } else {
            self.to_string()
        };
        let mut response = (
            status,
            Json(Body {
                error: Detail {
                    code,
                    message: &message,
                },
            }),
        )
            .into_response();
        if status.is_server_error() {
            response.extensions_mut().insert(Report(chain(&self)));
        }
        response
    }
}

/// Answers a request whose handler panicked, for `CatchPanicLayer`. A panic
/// is a bug: the client gets a 500 with the fixed message, and `observe` logs
/// the panic's message, location and backtrace once, from the response's
/// report. (The location and backtrace come from the panic hook that `main`
/// installs, `telemetry::install_panic_hook`; without it, the message alone.)
pub(super) fn panicked(payload: Box<dyn Any + Send + 'static>) -> Response {
    let message = match payload.downcast::<String>() {
        Ok(message) => *message,
        Err(payload) => payload
            .downcast_ref::<&str>()
            .map_or("(no message)", |s| s)
            .to_owned(),
    };
    let trace = crate::telemetry::take_request_panic().unwrap_or_default();
    ApiError::Panicked(format!("{message}{trace}")).into_response()
}
