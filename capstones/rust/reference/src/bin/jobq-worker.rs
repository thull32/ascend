//! `jobq-worker`: claims jobs from one queue of a jobq server and runs them.
//! SPEC.md describes the environment variables that configure it and the
//! kinds of job it knows.

use anyhow::Context as _;
use jobq::config::WorkerConfig;
use jobq::worker::{HttpApi, Worker};
use jobq::{shutdown, telemetry};
use tokio_util::sync::CancellationToken;
use tracing::info;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = WorkerConfig::from_env().context("invalid configuration")?;
    telemetry::init(config.log_level);
    let signalled = shutdown::signalled().context("installing signal handlers")?;

    let worker = config.worker;
    let api = HttpApi::new(&config.url, worker.queue.clone(), worker.id.clone())
        .context("building the HTTP client")?;
    info!(
        url = %config.url,
        queue = %worker.queue,
        worker = %worker.id,
        concurrency = worker.concurrency,
        "starting"
    );

    let shutdown = CancellationToken::new();
    let stop = shutdown.clone();
    tokio::spawn(async move {
        let signal = signalled.await;
        info!(signal, "shutting down");
        stop.cancel();
    });
    Worker::new(api, worker).run(shutdown).await;
    Ok(())
}
