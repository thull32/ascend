//! Quiz: `#[error(transparent)]` on the internal variant.
use anyhow::Context;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("order {0} not found")]
    NotFound(u64),
    #[error("order {0} has already shipped")]
    AlreadyShipped(u64),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}
// in into_response: other => (status, Json(body(other.to_string())))

fn main() {
    let cause: anyhow::Result<()> =
        Err(anyhow::anyhow!("connection refused")).context("connecting to 10.0.4.7:5432");
    let e = ApiError::from(cause.unwrap_err());
    println!("what a default arm would send: {e}");
}
