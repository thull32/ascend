//! The HTTP server: accepts connections, serves a router on each, and shuts
//! down gracefully.
//!
//! Milestone 4. `axum::serve(listener, app).with_graceful_shutdown(...)` gets
//! you most of the way, and is a fine first version. It sets no timeouts on
//! connections, though, and the spec wants one on every inbound operation:
//! reading headers, reading bodies, writing responses, idle keep-alive
//! connections. Getting those means an accept loop of your own on
//! `hyper::server::conn::http1` (whose `header_read_timeout` needs a timer)
//! and `hyper_util::server::graceful::GracefulShutdown`.

use std::time::Duration;

use axum::Router;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

/// How a server stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Drain {
    /// Every request in flight at shutdown finished.
    Clean,
    /// The drain timeout passed first, and the requests still running were
    /// dropped.
    TimedOut,
}

/// Serves `app` on `listener` until `shutdown` is cancelled, then:
///
/// 1. closes the listener, so new connections are refused;
/// 2. lets requests in flight finish, for up to `drain_timeout`;
/// 3. drops the connections still open, which cancels their handlers.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    shutdown: CancellationToken,
    drain_timeout: Duration,
) -> Drain {
    todo!("milestone 4: accept until shutdown, then drain for up to drain_timeout")
}
