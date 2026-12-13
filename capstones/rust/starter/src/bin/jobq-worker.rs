//! `jobq-worker`: claims jobs from one queue of a jobq server and runs them.
//! SPEC.md describes the environment variables that configure it and the
//! kinds of job it knows.

/// Milestone 4: build an `HttpApi` and a `worker::Worker`, and run it until
/// SIGTERM or SIGINT (`shutdown::signalled`), then let it drain. Milestone
/// 5: configuration from `WorkerConfig::from_env`, JSON logs.
#[allow(clippy::todo)] // until you write it: see the allowance in lib.rs
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    todo!("milestones 4 and 5: configuration, logs, the worker, and its shutdown")
}
