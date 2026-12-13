// aux: the two-stage shutdown transcript (SIGTERM, a bounded drain, then bounded background tasks)
use std::convert::Infallible;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::routing::get;
use futures::StreamExt;
use tokio::sync::watch;
use tokio_util::task::TaskTracker;

const DRAIN_TIMEOUT: Duration = Duration::from_secs(3);
const TASK_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Clone)]
struct AppState {
    tasks: TaskTracker,
    started: Instant,
}

fn log(started: Instant, what: &str) {
    println!("{:>5.2}s  {what}", started.elapsed().as_secs_f64());
}

async fn slow(State(s): State<AppState>) -> &'static str {
    tokio::time::sleep(Duration::from_secs(1)).await;
    log(s.started, "/slow: responding");
    "slow done\n"
}

/// Answers at once, then keeps persisting in the background.
async fn reply(State(s): State<AppState>) -> &'static str {
    s.tasks.spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        log(s.started, "background task: reply persisted");
    });
    "accepted\n"
}

/// One chunk, then nothing: a client that stalled mid-stream.
async fn stream() -> Body {
    let first = futures::stream::once(async { Ok::<_, Infallible>(Bytes::from_static(b"tick\n")) });
    Body::from_stream(first.chain(futures::stream::pending()))
}

async fn sigterm() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("installing a SIGTERM handler should succeed");
    term.recv().await;
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let state = AppState {
        tasks: TaskTracker::new(),
        started: Instant::now(),
    };
    let app = Router::new()
        .route("/slow", get(slow))
        .route("/reply", get(reply))
        .route("/stream", get(stream))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:47102").await?;
    log(state.started, "listening");

    // Stage 1: stop accepting on SIGTERM, drain open connections, bounded.
    let (draining_tx, mut draining) = watch::channel(false);
    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
        sigterm().await;
        let _ = draining_tx.send(true);
    });
    let started = state.started;
    let deadline = async move {
        let _ = draining.wait_for(|d| *d).await;
        log(started, "SIGTERM: listener closed, draining connections");
        tokio::time::sleep(DRAIN_TIMEOUT).await;
    };
    tokio::select! {
        result = server.into_future() => { result?; log(started, "drain: every connection closed"); }
        () = deadline => log(started, "drain: deadline passed, abandoning open connections"),
    }

    // Stage 2: let tracked background tasks finish, bounded.
    state.tasks.close();
    match tokio::time::timeout(TASK_TIMEOUT, state.tasks.wait()).await {
        Ok(()) => log(started, "tasks: all finished"),
        Err(_) => log(started, "tasks: deadline passed, abandoning the rest"),
    }
    log(started, "exiting 0");
    Ok(())
}
