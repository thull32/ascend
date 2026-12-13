//! The HTTP API of SPEC.md, over any [`Store`].
//!
//! Milestone 2. [`router`] returns an axum `Router` with every endpoint, and
//! the middleware every request goes through: a request id and a span, an
//! access log line and metrics (`observe.rs`), a body limit and a body read
//! timeout. Errors become responses in one place, `ApiError`'s
//! `IntoResponse` (`error.rs`), so handlers return `Result<_, ApiError>` and
//! use `?`.

use axum::Router;
use tokio_util::sync::CancellationToken;

use crate::store::Store;

mod error;
mod extract;
mod handlers;
mod metrics;
mod observe;

use metrics::Metrics;

/// The largest request body the API reads: 64 KiB.
pub const MAX_BODY: usize = 64 * 1024;

/// What every handler shares, as axum state (`State<Arc<App<S>>>`).
struct App<S> {
    store: S,
    metrics: Metrics,
    /// Cancelled when the server begins to shut down, so that `/readyz`
    /// reports not ready while requests in flight finish.
    shutdown: CancellationToken,
}

/// The API over `store`. `shutdown` is the server's shutdown signal: once it
/// is cancelled, `/readyz` answers 503.
pub fn router<S: Store>(store: S, shutdown: CancellationToken) -> Router {
    todo!(
        "milestone 2: one route per endpoint, a fallback (404) and a method_not_allowed_fallback (405) \
         in the error format, then the layers: body limit, body read timeout, observe"
    )
}
