//! `jobq`: serves the jobq HTTP API on Postgres. SPEC.md describes the API
//! and the environment variables that configure it.
//!
//! Start-up order: configuration, logging, signal handlers, the database
//! (connect, then migrate), and only then the listener, so that a server
//! that accepts connections has a current schema. Any failure before
//! serving exits non-zero with the reason on stderr.

use std::time::Duration;

use anyhow::Context as _;
use jobq::config::ServerConfig;
use jobq::serve::{Drain, serve};
use jobq::store::{PgStore, PgStoreConfig};
use jobq::{api, shutdown, telemetry};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

/// How long closing the database pool may take at exit. Idle connections
/// close in milliseconds; this bounds the case of a database that has
/// stopped answering, which must not hold the process past its shutdown.
const POOL_CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = ServerConfig::from_env().context("invalid configuration")?;
    telemetry::init(config.log_level);
    telemetry::install_panic_hook();
    let signalled = shutdown::signalled().context("installing signal handlers")?;

    let store_config = PgStoreConfig {
        backoff_base: config.backoff_base,
        timeout: config.db_timeout,
    };
    let store = PgStore::connect(config.database.clone(), store_config)
        .await
        .context("connecting to the database")?;
    store.migrate().await.context("migrating the database")?;

    let listener = TcpListener::bind(&config.addr)
        .await
        .with_context(|| format!("listening on {}", config.addr))?;
    info!(addr = %listener.local_addr()?, "listening");

    let shutdown = CancellationToken::new();
    let app = api::router(store.clone(), shutdown.clone());
    let stop = shutdown.clone();
    tokio::spawn(async move {
        let signal = signalled.await;
        info!(signal, "shutting down");
        stop.cancel();
    });

    if serve(listener, app, shutdown, config.shutdown_timeout).await == Drain::TimedOut {
        warn!(timeout = ?config.shutdown_timeout, "the shutdown timed out: requests still running were cut off");
    }
    if tokio::time::timeout(POOL_CLOSE_TIMEOUT, store.close())
        .await
        .is_err()
    {
        warn!("closing the database pool timed out");
    }
    info!("stopped");
    Ok(())
}
