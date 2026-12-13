//! The HTTP server: accepts connections, serves a router on each, and shuts
//! down gracefully.
//!
//! `axum::serve` would do most of this, but it sets no timeouts on the
//! connections it serves, and the spec wants one on every inbound operation.
//! This loop is `axum::serve`'s, with hyper's header read timeout switched on,
//! a write timeout of our own ([`WriteTimeout`]), and the connections owned by
//! a `JoinSet`, so that a shutdown that runs out of time can drop them. (The
//! body read timeout is a layer of the router: see `api`.)

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use tokio::time::Sleep;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

/// How long a client may take to send a request's headers. It also bounds an
/// idle keep-alive connection: the wait for the next request's headers starts
/// when the previous response is written.
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a write to a client may make no progress: a client that stops
/// reading its response is disconnected rather than kept forever.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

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
        let stream = TokioIo::new(WriteTimeout::new(stream, WRITE_TIMEOUT));
        let connection = graceful.watch(http.serve_connection(stream, service));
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

/// A stream whose writes fail with `TimedOut` once the peer has accepted no
/// bytes for `timeout`. Reads pass through untouched.
///
/// The timer starts when a write first has to wait, and is cleared by any
/// progress, so a slow but steady reader is never cut off; only a stalled one
/// is.
pub struct WriteTimeout<S> {
    inner: S,
    timeout: Duration,
    /// Running while a write is waiting for the peer.
    stalled: Option<Pin<Box<Sleep>>>,
}

impl<S> WriteTimeout<S> {
    /// Wraps `inner`.
    pub fn new(inner: S, timeout: Duration) -> Self {
        WriteTimeout {
            inner,
            timeout,
            stalled: None,
        }
    }

    /// Turns a write that is waiting into an error once the timer runs out.
    fn waiting<T>(
        &mut self,
        cx: &mut Context<'_>,
        poll: Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        if poll.is_ready() {
            self.stalled = None;
            return poll;
        }
        let timeout = self.timeout;
        let stalled = self
            .stalled
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(timeout)));
        // Polling the timer registers this task to be woken when it fires.
        match stalled.as_mut().poll(cx) {
            Poll::Ready(()) => Poll::Ready(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the client accepted no bytes within the write timeout",
            ))),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for WriteTimeout<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for WriteTimeout<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let poll = Pin::new(&mut self.inner).poll_write(cx, buf);
        self.waiting(cx, poll)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let poll = Pin::new(&mut self.inner).poll_flush(cx);
        self.waiting(cx, poll)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let poll = Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
        self.waiting(cx, poll)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_stalled_reader_times_out_the_write() {
        // A pipe that holds 16 bytes, whose far end reads nothing.
        let (near, _far) = tokio::io::duplex(16);
        let mut near = WriteTimeout::new(near, Duration::from_secs(30));
        let began = tokio::time::Instant::now();
        let err = near.write_all(&[0; 64]).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert_eq!(began.elapsed(), Duration::from_secs(30));
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_reader_is_not_cut_off() {
        let (near, mut far) = tokio::io::duplex(16);
        let mut near = WriteTimeout::new(near, Duration::from_secs(30));
        let reader = tokio::spawn(async move {
            let mut got = Vec::new();
            let mut buf = [0; 16];
            while got.len() < 64 {
                tokio::time::sleep(Duration::from_secs(20)).await; // under the timeout each time
                let n = far.read(&mut buf).await.unwrap();
                got.extend_from_slice(&buf[..n]);
            }
            got
        });
        near.write_all(&[7; 64]).await.unwrap();
        assert_eq!(reader.await.unwrap(), vec![7; 64]);
    }
}
