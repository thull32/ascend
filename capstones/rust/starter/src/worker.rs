//! The worker: claims jobs from one queue over HTTP and runs them, a bounded
//! number at a time, keeping their leases alive while they run.
//!
//! Milestone 4. The parts to design: a loop that claims as many jobs as it
//! has free slots (a `tokio::sync::Semaphore` is one way to count them), and
//! waits a poll interval after a claim that came back short or failed; a task
//! per job that races its handler against a heartbeat loop (every third of
//! the lease) and against the end of the shutdown; and a shutdown that stops
//! claiming, lets running jobs finish and report for up to the shutdown
//! timeout, then cancels them. Write down, in comments, which futures may be
//! dropped part-way and why that is safe.

use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::rules::{QueueName, WorkerId};

mod client;
mod kinds;

pub use client::{Api, CallError, ClaimedJob, HttpApi};

/// What a worker works on, and how (SPEC.md, "The worker").
#[derive(Debug, Clone)]
pub struct Config {
    /// The queue it claims from.
    pub queue: QueueName,
    /// The name it holds leases under.
    pub id: WorkerId,
    /// The most jobs it holds at once, running or being claimed.
    pub concurrency: usize,
    /// How long each lease lasts; it heartbeats every third of it.
    pub lease: Duration,
    /// How long it waits after a claim that found fewer jobs than it asked
    /// for, or failed.
    pub poll: Duration,
    /// How long a shutdown waits for running jobs before cancelling them.
    pub shutdown_timeout: Duration,
}

/// Runs the jobs of one queue, talking to the server through `A`. Being
/// generic over [`Api`] lets tests run it against a fake server.
pub struct Worker<A> {
    api: A,
    config: Config,
}

impl<A: Api> Worker<A> {
    /// A worker that talks to the server through `api`.
    pub fn new(api: A, config: Config) -> Self {
        Worker { api, config }
    }

    /// Claims and runs jobs until `shutdown` is cancelled, then drains.
    pub async fn run(self, shutdown: CancellationToken) {
        todo!("milestone 4: the claim loop, a task per job with heartbeats, then the drain")
    }
}
