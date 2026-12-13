//! The HTTP API of SPEC.md, over any [`Store`].
//!
//! [`router`] returns an axum `Router` with every endpoint and the middleware
//! that every request goes through: an id, a span, an access log line and
//! metrics (`observe`), a body limit, a body read timeout, and a net for
//! panics. Errors become responses in one place, `ApiError`'s
//! `IntoResponse` (see `error.rs`).

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware;
use axum::routing::{get, post};
use tokio_util::sync::CancellationToken;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::timeout::RequestBodyTimeoutLayer;

use crate::store::Store;

mod error;
mod extract;
mod handlers;
mod metrics;
mod observe;

use metrics::Metrics;

/// The largest request body the API reads: 64 KiB.
pub const MAX_BODY: usize = 64 * 1024;

/// How long a client may take to send a request's body.
const BODY_TIMEOUT: Duration = Duration::from_secs(30);

/// What every handler shares.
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
    use handlers::{
        cancel, claim, complete, enqueue, fail, get_job, healthz, heartbeat, metrics, readyz, stats,
    };

    let app = Arc::new(App {
        store,
        metrics: Metrics::new(),
        shutdown,
    });
    Router::new()
        .route("/v1/queues/{queue}/jobs", post(enqueue::<S>))
        .route("/v1/queues/{queue}/claim", post(claim::<S>))
        .route("/v1/queues/{queue}/stats", get(stats::<S>))
        .route("/v1/jobs/{id}", get(get_job::<S>).delete(cancel::<S>))
        .route("/v1/jobs/{id}/heartbeat", post(heartbeat::<S>))
        .route("/v1/jobs/{id}/complete", post(complete::<S>))
        .route("/v1/jobs/{id}/fail", post(fail::<S>))
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz::<S>))
        .route("/metrics", get(metrics::<S>))
        // axum answers these two itself, with an empty body; the spec wants
        // its error format. axum still adds the `Allow` header to a 405.
        .fallback(|| async { error::ApiError::NoRoute })
        .method_not_allowed_fallback(|| async { error::ApiError::MethodNotAllowed })
        // Layers wrap what is above them: `observe` is outermost, so it sees
        // every response, the panic net's included.
        .layer(CatchPanicLayer::custom(error::panicked))
        .layer(RequestBodyTimeoutLayer::new(BODY_TIMEOUT))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn_with_state(
            app.clone(),
            observe::observe::<S>,
        ))
        .with_state(app)
}
