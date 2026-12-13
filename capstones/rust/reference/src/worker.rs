//! The worker: claims jobs from one queue over HTTP and runs them, a bounded
//! number at a time, keeping their leases alive while they run.
//!
//! Each job runs in a task of its own, which races three futures: the
//! handler, a loop that heartbeats the lease, and the shutdown's last resort.
//! Whichever finishes first decides what happens to the job, and the others
//! are dropped. Cancellation is drop: a handler is stopped by dropping it.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::time::{Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tracing::{Instrument, info, info_span, warn};

use crate::job::{Failure, JobId};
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

/// Runs the jobs of one queue.
pub struct Worker<A> {
    api: Arc<A>,
    config: Config,
}

impl<A: Api> Worker<A> {
    /// A worker that talks to the server through `api`.
    pub fn new(api: A, config: Config) -> Self {
        Worker {
            api: Arc::new(api),
            config,
        }
    }

    /// Claims and runs jobs until `shutdown` is cancelled. Then it stops
    /// claiming and waits for the jobs it holds to finish and be reported, for
    /// up to the shutdown timeout, after which it cancels them and returns:
    /// their leases expire and another worker runs them again.
    pub async fn run(self, shutdown: CancellationToken) {
        let Config {
            concurrency,
            lease,
            poll,
            shutdown_timeout,
            ..
        } = self.config;
        // One permit per job held: running, or asked for in a claim.
        let slots = Arc::new(Semaphore::new(concurrency));
        let jobs = TaskTracker::new();
        // Cancelled only when the drain runs out of time.
        let abandon = CancellationToken::new();

        while !shutdown.is_cancelled() {
            // Wait for a free slot, then take every other free one: the claim
            // asks for that many jobs.
            let mut held = tokio::select! {
                permit = slots.clone().acquire_owned() => match permit {
                    Ok(permit) => permit,
                    Err(_) => break, // closed: never, since nothing closes it
                },
                () = shutdown.cancelled() => break,
            };
            while let Ok(more) = slots.clone().try_acquire_owned() {
                held.merge(more);
            }
            let asked = held.num_permits();

            // Not raced against `shutdown`: a claim the server has granted
            // must reach us, or its jobs would sit out their leases unrun.
            // The client's request timeout bounds it instead.
            let claimed = self.api.claim(asked, lease).await.unwrap_or_else(|e| {
                warn!(error = %crate::error::chain(&e), "claim failed");
                Vec::new()
            });
            let got = claimed.len();
            for job in claimed {
                // Each job takes one of the slots the claim asked for. A
                // server that sent more than that broke the protocol; the
                // extra jobs are left to their leases.
                let Some(slot) = held.split(1) else {
                    warn!(job_id = %job.id, "the claim returned more jobs than asked for; ignoring this one");
                    continue;
                };
                let span = info_span!("job", job_id = %job.id, attempt = job.attempt);
                let task = process(self.api.clone(), job, lease, abandon.clone());
                jobs.spawn(
                    async move {
                        task.await;
                        drop(slot); // the job is reported: its slot is free
                    }
                    .instrument(span),
                );
            }
            drop(held); // gives back the slots the claim did not fill

            if got < asked {
                tokio::select! {
                    () = tokio::time::sleep(poll) => {}
                    () = shutdown.cancelled() => {}
                }
            }
        }

        info!(running = jobs.len(), timeout = ?shutdown_timeout, "draining: waiting for running jobs");
        jobs.close();
        if tokio::time::timeout(shutdown_timeout, jobs.wait())
            .await
            .is_err()
        {
            warn!(
                running = jobs.len(),
                "drain timed out: cancelling the jobs still running, which are left to their leases"
            );
            abandon.cancel();
            jobs.wait().await;
        }
        info!("stopped");
    }
}

/// How a job's run ended.
enum Outcome {
    /// The handler returned.
    Finished(Result<serde_json::Value, Failure>),
    /// The server took the lease away: someone else may be running the job.
    LeaseLost,
    /// The shutdown ran out of time.
    Abandoned,
}

/// Runs one job while heartbeating its lease, then reports the outcome,
/// unless the job was cancelled first.
async fn process<A: Api>(
    api: Arc<A>,
    job: ClaimedJob,
    lease: Duration,
    abandon: CancellationToken,
) {
    let outcome = tokio::select! {
        result = kinds::run(&job) => Outcome::Finished(result),
        () = keep_leased(&*api, job.id, lease) => Outcome::LeaseLost,
        () = abandon.cancelled() => Outcome::Abandoned,
    };
    // The losers of the race are dropped here. Dropping the handler cancels
    // it (it is written to allow that); dropping a heartbeat in flight is
    // harmless, since a heartbeat only extends a lease. The report below is
    // not raced against `abandon`: a job whose handler has finished is
    // reported even if the drain runs out meanwhile (the client's request
    // timeout bounds it), since dropping the report would waste the work.
    let reported = match outcome {
        Outcome::Finished(Ok(result)) => {
            info!("job succeeded");
            api.complete(job.id, result).await
        }
        Outcome::Finished(Err(failure)) => {
            let retry = matches!(failure, Failure::Retryable(_));
            info!(error = failure.message(), retry, "job failed");
            api.fail(job.id, failure).await
        }
        Outcome::LeaseLost => {
            warn!("lease lost: the job was cancelled, and is not reported");
            return;
        }
        Outcome::Abandoned => {
            warn!("the job was cancelled by the shutdown, and is left to its lease");
            return;
        }
    };
    if let Err(e) = reported {
        warn!(error = %crate::error::chain(&e), "reporting the outcome failed: the job is left to its lease");
    }
}

/// Heartbeats job `id` every third of `lease`, and returns only when the
/// server says the lease is lost. Other failures are retried at the next
/// tick: the lease has two more thirds to go.
async fn keep_leased<A: Api>(api: &A, id: JobId, lease: Duration) {
    let period = lease / 3;
    let mut ticks = tokio::time::interval_at(Instant::now() + period, period);
    // After a slow heartbeat, wait a whole period again rather than send a
    // burst to catch up.
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        match api.heartbeat(id, lease).await {
            Ok(()) => {}
            Err(e) if e.is_lease_lost() => return,
            Err(e) => {
                warn!(error = %crate::error::chain(&e), "heartbeat failed; retrying at the next tick");
            }
        }
    }
}

#[cfg(test)]
mod tests;
