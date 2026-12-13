//! Where jobs are kept: the [`Store`] trait and its two implementations.
//!
//! [`MemoryStore`] keeps jobs in a map behind a mutex (milestone 2, and the
//! fake that the API's tests run against); [`PgStore`] keeps them in Postgres
//! (milestone 3). Both apply the transitions of [`crate::job`], so they differ
//! only in how they find, lock and save jobs. `tests/store.rs` holds both to
//! the same contract.

use std::future::Future;
use std::time::Duration;

use serde_json::Value;
use time::OffsetDateTime;

use crate::Error;
use crate::job::{Failure, Job, JobId, NewJob, Stats, to_micros};
use crate::rules::{ClaimLimit, QueueName, WorkerId};

mod memory;
mod postgres;

pub use memory::MemoryStore;
pub use postgres::{PgStore, PgStoreConfig};

/// Keeps jobs and applies the rules of [`crate::job`] to them atomically.
///
/// Methods that act on one job return [`Error::NotFound`] if there is no such
/// job, and the error of the transition they apply ([`Error::LeaseLost`],
/// [`Error::NotCancellable`]). A failure of the store itself is
/// [`Error::Unavailable`] if it did not answer in time, otherwise
/// [`Error::Internal`].
///
/// The methods return `impl Future + Send` rather than being `async fn`, so
/// that generic callers (the API's handlers, spawned by the server on any
/// thread) know the futures are `Send`. Implementations write `async fn`.
pub trait Store: Send + Sync + 'static {
    /// Creates a queued job. If `job` carries an idempotency key already used
    /// on its queue, creates nothing: returns the job that holds the key if the
    /// fingerprints match, and [`Error::IdempotencyConflict`] if not.
    fn enqueue(&self, job: NewJob) -> impl Future<Output = Result<Enqueued, Error>> + Send;

    /// The job with this id.
    fn get(&self, id: JobId) -> impl Future<Output = Result<Job, Error>> + Send;

    /// Cancels a queued job.
    fn cancel(&self, id: JobId) -> impl Future<Output = Result<Job, Error>> + Send;

    /// Buries the queue's jobs whose lease expired on their last attempt, then
    /// hands up to `limit` ready jobs to `worker` for `lease`, in
    /// [claim order](Job::claim_order). Concurrent claims never return the
    /// same job, and never wait for one another.
    fn claim(
        &self,
        queue: &QueueName,
        worker: &WorkerId,
        limit: ClaimLimit,
        lease: Duration,
    ) -> impl Future<Output = Result<Claimed, Error>> + Send;

    /// Extends `worker`'s live lease on the job to `now + lease`.
    fn heartbeat(
        &self,
        id: JobId,
        worker: &WorkerId,
        lease: Duration,
    ) -> impl Future<Output = Result<Job, Error>> + Send;

    /// Marks the job succeeded with `result`, if `worker` holds a live lease.
    fn complete(
        &self,
        id: JobId,
        worker: &WorkerId,
        result: Value,
    ) -> impl Future<Output = Result<Job, Error>> + Send;

    /// Records a failed attempt, if `worker` holds a live lease: the job is
    /// queued again after a backoff, or dead.
    fn fail(
        &self,
        id: JobId,
        worker: &WorkerId,
        failure: Failure,
    ) -> impl Future<Output = Result<Job, Error>> + Send;

    /// The queue's jobs counted by state.
    fn stats(&self, queue: &QueueName) -> impl Future<Output = Result<Stats, Error>> + Send;

    /// Whether the store can serve requests.
    fn ping(&self) -> impl Future<Output = Result<(), Error>> + Send;
}

/// What an enqueue did.
#[derive(Debug, Clone, PartialEq)]
pub enum Enqueued {
    /// A new job.
    Created(Job),
    /// The job that already held the idempotency key, as it is now.
    Existing(Job),
}

/// What a claim did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Claimed {
    /// The jobs handed to the worker, in claim order.
    pub jobs: Vec<Job>,
    /// The jobs the claim buried because their lease expired on the last
    /// attempt. Nobody asked for them, but the caller may count or log them.
    pub expired: Vec<Job>,
}

/// Reads the clock for one operation, at the precision Postgres keeps. Both
/// stores use the server's clock rather than the database's, so that they
/// agree, and so that a whole operation sees one time.
fn now() -> OffsetDateTime {
    to_micros(OffsetDateTime::now_utc())
}
