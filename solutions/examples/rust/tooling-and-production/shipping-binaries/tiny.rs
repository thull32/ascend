use std::net::SocketAddr;

use axum::{Router, routing::get};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};

/// The commit this binary was built from, if the build said (`GIT_COMMIT=… cargo build`).
const BUILD_ID: &str = match option_env!("GIT_COMMIT") {
    Some(sha) if !sha.is_empty() => sha,
    _ => "dev",
};

async fn healthz() -> &'static str {
    "ok\n"
}

async fn version() -> String {
    format!("{BUILD_ID}\n")
}

async fn terminated() {
    let mut term = signal(SignalKind::terminate()).expect("installing a SIGTERM handler");
    tokio::select! {
        _ = term.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let host: [u8; 4] = if std::env::var_os("IN_CONTAINER").is_some() {
        [0, 0, 0, 0]
    } else {
        [127, 0, 0, 1]
    };
    let port = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(47123);
    let listener = TcpListener::bind(SocketAddr::from((host, port))).await?;
    eprintln!(
        "listening on {}, build {BUILD_ID}, {} Tokio workers, available_parallelism = {:?}",
        listener.local_addr()?,
        tokio::runtime::Handle::current().metrics().num_workers(),
        std::thread::available_parallelism().map(usize::from),
    );
    let app = Router::new()
        .route("/healthz", get(healthz))
        .route("/version", get(version));
    axum::serve(listener, app)
        .with_graceful_shutdown(terminated())
        .await?;
    eprintln!("drained, exiting");
    Ok(())
}
