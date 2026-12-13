//! The server over real sockets: graceful shutdown and connection timeouts.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::routing::get;
use jobq::serve::{Drain, HEADER_READ_TIMEOUT, serve};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// A server whose `/slow` handler announces that it started, then waits
/// until the test releases it.
struct Server {
    addr: std::net::SocketAddr,
    shutdown: CancellationToken,
    started: Arc<Notify>,
    release: Arc<Semaphore>,
    task: JoinHandle<Drain>,
}

async fn start(drain_timeout: Duration) -> Server {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Semaphore::new(0));
    let app = Router::new()
        .route("/fast", get(|| async { "fast" }))
        .route(
            "/slow",
            get({
                let (started, release) = (started.clone(), release.clone());
                move || async move {
                    started.notify_one();
                    let _permit = release.acquire().await.unwrap();
                    "slow"
                }
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shutdown = CancellationToken::new();
    let task = tokio::spawn(serve(listener, app, shutdown.clone(), drain_timeout));
    Server {
        addr,
        shutdown,
        started,
        release,
        task,
    }
}

async fn send_get(addr: std::net::SocketAddr, path: &str) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: test\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    stream
}

/// Reads until the server closes the connection.
async fn read_all(stream: &mut TcpStream) -> String {
    let mut response = Vec::new();
    let _ = stream.read_to_end(&mut response).await;
    String::from_utf8_lossy(&response).into_owned()
}

#[tokio::test]
async fn shutdown_refuses_new_connections_and_finishes_requests_in_flight() {
    let server = start(Duration::from_secs(10)).await;
    let mut in_flight = send_get(server.addr, "/slow").await;
    server.started.notified().await;

    server.shutdown.cancel();
    // The listener closes as soon as the accept loop sees the cancellation.
    let mut refused = false;
    for _ in 0..100 {
        if TcpStream::connect(server.addr).await.is_err() {
            refused = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(refused, "new connections are refused once shutdown begins");
    assert!(
        !server.task.is_finished(),
        "the server waits for the request in flight"
    );

    server.release.add_permits(1);
    let response = read_all(&mut in_flight).await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.ends_with("slow"), "{response}");
    assert_eq!(server.task.await.unwrap(), Drain::Clean);
}

#[tokio::test]
async fn an_idle_keep_alive_connection_does_not_hold_up_shutdown() {
    let server = start(Duration::from_secs(10)).await;
    let mut idle = send_get(server.addr, "/fast").await;
    let mut buf = [0; 1024];
    let n = idle.read(&mut buf).await.unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 200"));

    server.shutdown.cancel();
    let drain = tokio::time::timeout(Duration::from_secs(5), server.task).await;
    assert_eq!(drain.unwrap().unwrap(), Drain::Clean);
    assert_eq!(
        idle.read(&mut buf).await.unwrap(),
        0,
        "the idle connection was closed"
    );
}

#[tokio::test]
async fn the_drain_timeout_cuts_off_slow_requests() {
    let server = start(Duration::from_millis(100)).await;
    let mut stuck = send_get(server.addr, "/slow").await;
    server.started.notified().await;

    let began = tokio::time::Instant::now();
    server.shutdown.cancel();
    assert_eq!(server.task.await.unwrap(), Drain::TimedOut);
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "took {:?}",
        began.elapsed()
    );
    assert_eq!(
        read_all(&mut stuck).await,
        "",
        "the connection was closed without an answer"
    );
    assert_eq!(
        server.release.available_permits(),
        0,
        "the handler was dropped, not run to the end"
    );
}

/// On the paused clock, time jumps ahead whenever every task waits, so the
/// header timeout passes at once while the client waits on its socket. (The
/// same timer bounds an idle keep-alive connection, but a test of that on the
/// paused clock is racy: the clock can jump while the client waits for the
/// first response's bytes, and real time would take five seconds.)
#[tokio::test(start_paused = true)]
async fn a_client_that_sends_no_headers_is_disconnected() {
    let server = start(Duration::from_secs(10)).await;
    let mut silent = TcpStream::connect(server.addr).await.unwrap();
    let began = tokio::time::Instant::now();
    let mut buf = [0; 1024];
    let n = silent.read(&mut buf).await.unwrap_or(0);
    let answer = String::from_utf8_lossy(&buf[..n]).into_owned();
    assert!(n == 0 || answer.starts_with("HTTP/1.1 408"), "{answer}");
    assert!(
        began.elapsed() >= HEADER_READ_TIMEOUT,
        "closed after {:?}",
        began.elapsed()
    );
    server.shutdown.cancel();
}
