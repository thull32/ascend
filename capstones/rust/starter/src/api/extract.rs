//! Extractors that check requests in the spec's order and answer in its
//! error format: 415, then 413, then 400, then 404.

use axum::body::Bytes;
use axum::extract::{FromRequest, Request};
use serde::de::DeserializeOwned;

use super::error::ApiError;

/// A JSON request body, decoded into `T`, and the bytes it came from.
///
/// Milestone 2. Unlike `axum::Json`, it must accept only `application/json`
/// (any parameters, any case), answer 413 above `MAX_BODY`, insist on a
/// single JSON object, and say which member is at fault when decoding fails
/// (`serde_path_to_error` knows where decoding was).
pub(super) struct JsonBody<T> {
    pub(super) value: T,
    /// The body exactly as sent: idempotency fingerprints hash it.
    pub(super) bytes: Bytes,
}

impl<S, T> FromRequest<S> for JsonBody<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        todo!(
            "milestone 2: 415 unless application/json, 413 over the limit, 400 unless one valid object"
        )
    }
}
