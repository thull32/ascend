//! The build service: `ascend-builder`.
//!
//! Runs compilers on learners' code, so it holds nothing but the prepared
//! toolchains and a shared token: no database URL, no API keys. The API sends
//! it jobs over the private network (`BUILDER_URL`); it has no public domain.
//! It returns wasm bytes and diagnostics, never anything the grader would
//! run natively.
//!
//! Environment: `BUILDER_TOKEN` (required, 32+ characters), `BUILDER_DIR`
//! (default `/opt/ascend/builder`), `BUILDER_SLOTS`, `BUILDER_TIMEOUT_SECS`,
//! `HOST`/`PORT` (default `::`/`8080`), `LOG_JSON`, `RUST_LOG`.
use std::future::IntoFuture;
use std::path::PathBuf;
use std::time::Duration;

use ascend_builder::service::router;
use ascend_builder::{Builder, Options};

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let json_logs = env("LOG_JSON").is_none_or(|v| v == "true" || v == "1");
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,ascend_builder=info"));
    if json_logs {
        tracing_subscriber::fmt().json().with_env_filter(filter).init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }

    let token = env("BUILDER_TOKEN").ok_or_else(|| anyhow::anyhow!("BUILDER_TOKEN is required"))?;
    anyhow::ensure!(token.len() >= 32, "BUILDER_TOKEN must be at least 32 characters");
    let dir = PathBuf::from(env("BUILDER_DIR").unwrap_or_else(|| "/opt/ascend/builder".into()));
    let mut options = Options::default();
    if let Some(slots) = env("BUILDER_SLOTS").and_then(|s| s.parse().ok()) {
        options.slots = slots;
    }
    if let Some(secs) = env("BUILDER_TIMEOUT_SECS").and_then(|s| s.parse().ok()) {
        options.build_timeout = Duration::from_secs(secs);
    }
    let slots = options.slots;
    // Also makes this process non-dumpable, so `/proc/<pid>/environ` (and the
    // token in it) is not readable by the toolchains it runs.
    let builder = tokio::task::spawn_blocking(move || Builder::load(&dir, options)).await??;
    let app = router(builder, &token);
    let addr =
        format!("{}:{}", env("HOST").unwrap_or_else(|| "::".into()), env("PORT").unwrap_or_else(|| "8080".into()));
    let addr =
        if addr.starts_with("::") { format!("[::]:{}", addr.rsplit(':').next().unwrap_or("8080")) } else { addr };
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(%addr, slots, "build service listening");

    // Graceful shutdown: stop accepting, let open builds finish (each is
    // bounded by the build timeout), and give up after the drain window.
    let (draining_tx, mut draining) = tokio::sync::watch::channel(false);
    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
        shutdown_signal().await;
        let _ = draining_tx.send(true);
    });
    let deadline = async move {
        if draining.wait_for(|started| *started).await.is_ok() {
            tokio::time::sleep(Duration::from_secs(25)).await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        result = server.into_future() => result?,
        () = deadline => tracing::warn!("builds still open after the drain timeout"),
    }
    Ok(())
}

/// Resolves on SIGTERM (what platforms send on deploy) or Ctrl-C.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
    tracing::info!("shutdown signal received, draining connections");
}
