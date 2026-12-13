//! `jobq`: serves the jobq HTTP API on Postgres. SPEC.md describes the API
//! and the environment variables that configure it.

/// Milestone 2: serve `api::router` over a `MemoryStore` on `JOBQ_ADDR`
/// (`tokio::net::TcpListener` and `axum::serve` will do for now).
///
/// Milestone 3: a `PgStore` instead, connected and migrated before the
/// server listens, so that a server that accepts connections has a current
/// schema. Milestone 4: shut down on SIGTERM or SIGINT as SPEC.md says, with
/// `serve::serve`, then close the pool. Milestone 5: configuration from
/// `ServerConfig::from_env`, JSON logs from `telemetry::init`.
///
/// Any failure before serving exits non-zero with the reason on stderr:
/// returning `anyhow::Result` from `main` does that.
#[allow(clippy::todo)] // until you write it: see the allowance in lib.rs
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    todo!("milestones 2 to 5: configuration, logs, store, listener, serve, shut down")
}
