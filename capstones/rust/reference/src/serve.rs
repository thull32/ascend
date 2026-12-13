//! The HTTP server: accepts connections, serves a router on each, and shuts
//! down gracefully.
//!
//! `axum::serve` would do most of this, but it sets no timeouts on the
//! connections it serves, and the spec wants one on every inbound operation.
//! This loop is `axum::serve`'s, with hyper's header read timeout switched on
//! and with the connections owned by a `JoinSet`, so that a shutdown that runs
//! out of time can drop them.

use std::time::Duration;

use axum::Router;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

/// How long a client may take to send a request's headers. It also bounds an
/// idle keep-alive connection: the wait for the next request's headers starts
/// when the previous response is written.
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);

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
/// 2. lets requests in flight finish, closing each connection once its
///    request is answered, for up to `drain_timeout`;
/// 3. drops the connections still open, which cancels their handlers.
///
/// It returns once every connection is closed.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    shutdown: CancellationToken,
    drain_timeout: Duration,
) -> Drain {
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT);
    let graceful = GracefulShutdown::new();
    let mut connections = JoinSet::new();

    loop {
        let stream = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(e) => {
                    // Out of file descriptors, most likely: wait for some to
                    // close rather than spin.
                    warn!(error = %e, "accepting a connection failed");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
            () = shutdown.cancelled() => break,
        };
        let service = TowerToHyperService::new(app.clone());
        let connection = graceful.watch(http.serve_connection(TokioIo::new(stream), service));
        connections.spawn(async move {
            if let Err(e) = connection.await {
                debug!(error = %e, "connection ended with an error");
            }
        });
        // Reap the connections that have closed, so the set does not grow.
        while connections.try_join_next().is_some() {}
    }

    drop(listener);
    info!(connections = connections.len(), timeout = ?drain_timeout, "draining");
    if tokio::time::timeout(drain_timeout, graceful.shutdown())
        .await
        .is_ok()
    {
        return Drain::Clean;
    }
    // Aborting a connection's task drops its handler wherever it is waiting,
    // which gives back its database connection: a handler must be cancel safe
    // (see `store::postgres`).
    connections.shutdown().await;
    Drain::TimedOut
}
