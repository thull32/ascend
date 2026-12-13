//! The HTTP face of the builder (feature `server`): `GET /healthz` and
//! `POST /build` with `Authorization: Bearer <BUILDER_TOKEN>`. The binary
//! (`src/main.rs`) runs [`serve`]; tests drive it directly.
use std::future::{Future, IntoFuture};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use sha2::{Digest, Sha256};

use crate::{BuildError, BuildRequest, Builder, Options};

/// Time after a build's deadline for what follows it: killing the job's
/// processes and waiting for their output pipes (up to 2 s), removing the
/// job directory, and sending the reply.
pub const REPLY_GRACE: Duration = Duration::from_secs(5);

/// How long [`serve`] waits for running builds after the shutdown signal:
/// the build timeout plus [`REPLY_GRACE`], so a build that started just
/// before the signal still finishes and is answered. Builds still waiting
/// for a slot are refused at once (503), since they could not also finish
/// in this window.
///
/// The platform must wait at least this long between SIGTERM and SIGKILL:
/// on Railway `RAILWAY_DEPLOYMENT_DRAINING_SECONDS` must be at least
/// `BUILDER_TIMEOUT_SECS + 5`, that is 35 with the default 30 s timeout
/// (it is set to 40).
pub fn drain_window(options: &Options) -> Duration {
    options.build_timeout + REPLY_GRACE
}

/// Serves `builder` on `listener` until `shutdown` resolves, then drains:
/// stops accepting connections, refuses builds still waiting for a slot,
/// lets running builds finish and be answered, and returns once they have,
/// or after [`drain_window`] if any are still open.
pub async fn serve(
    listener: tokio::net::TcpListener,
    builder: Builder,
    token: &str,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let window = drain_window(builder.options());
    let app = router(builder.clone(), token);
    let (draining_tx, mut draining) = tokio::sync::watch::channel(false);
    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
        shutdown.await;
        tracing::info!(window_secs = window.as_secs(), "draining: running builds finish, queued ones are refused");
        builder.close();
        let _ = draining_tx.send(true);
    });
    let deadline = async move {
        if draining.wait_for(|started| *started).await.is_ok() {
            tokio::time::sleep(window).await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        result = server.into_future() => result,
        () = deadline => {
            tracing::warn!("builds still open after the drain window");
            Ok(())
        }
    }
}

struct Service {
    builder: Builder,
    /// SHA-256 of the token, compared in constant time.
    token_hash: [u8; 32],
}

/// The service's routes: `GET /healthz` and `POST /build` (bearer token).
pub fn router(builder: Builder, token: &str) -> Router {
    let service = Arc::new(Service { builder, token_hash: Sha256::digest(token.as_bytes()).into() });
    Router::new()
        .route("/healthz", get(|| async { Json(serde_json::json!({ "status": "ok" })) }))
        .route("/build", post(build))
        // Two 64 KiB files, JSON-escaped, plus lint names. Larger files are
        // turned away by the builder with a diagnostic, not by this limit,
        // unless they are far over.
        .layer(DefaultBodyLimit::max(2 << 20))
        .with_state(service)
}

fn authorised(service: &Service, headers: &HeaderMap) -> bool {
    let Some(given) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return false;
    };
    let given: [u8; 32] = Sha256::digest(given.as_bytes()).into();
    // Constant time over equal-length digests.
    given.iter().zip(service.token_hash.iter()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// The token is checked before the body is parsed, so an unauthenticated
/// caller learns nothing about the request format.
async fn build(State(service): State<Arc<Service>>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if !authorised(&service, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let req: BuildRequest = match serde_json::from_slice(&body) {
        Ok(req) => req,
        Err(e) => return (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()).into_response(),
    };
    let language = req.language;
    match service.builder.build(req).await {
        Ok(output) => {
            let (in_use, total) = service.builder.slots();
            tracing::info!(
                ?language,
                elapsed_ms = output.elapsed_ms,
                diagnostics = output.diagnostics.len(),
                wasm_bytes = output.wasm.as_ref().map_or(0, Vec::len),
                in_use,
                total,
                "built"
            );
            Json(output).into_response()
        }
        Err(BuildError::Busy) => {
            ([(axum::http::header::RETRY_AFTER, "2")], StatusCode::SERVICE_UNAVAILABLE).into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "build failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
