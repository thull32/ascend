//! Jobs in memory, behind one mutex. Nothing survives the process.

use std::time::Duration;

use serde_json::Value;

use super::{Claimed, Enqueued, Store};
use crate::Error;
use crate::job::{Failure, Job, JobId, NewJob, Stats};
use crate::rules::{ClaimLimit, QueueName, WorkerId};

/// An in-memory [`Store`]: the store of milestone 2, and a fake for tests.
///
/// Milestone 2. Decide what it holds (the jobs by id; the idempotency keys
/// by queue and key, with their fingerprint and job) and what lock guards it.
/// Which `Mutex`, `std`'s or Tokio's, and why? The track's lesson on shared
/// state in async code has the rule.
#[derive(Debug)]
pub struct MemoryStore {}

impl MemoryStore {
    /// An empty store that backs failed jobs off from `backoff_base`.
    #[must_use]
    pub fn new(backoff_base: Duration) -> Self {
        todo!("milestone 2: an empty store")
    }
}

impl Store for MemoryStore {
    async fn enqueue(&self, new: NewJob) -> Result<Enqueued, Error> {
        todo!("milestone 2: create the job, or answer from the idempotency key's record")
    }

    async fn get(&self, id: JobId) -> Result<Job, Error> {
        todo!("milestone 2: the job, or Error::NotFound")
    }

    async fn cancel(&self, id: JobId) -> Result<Job, Error> {
        todo!("milestone 2: apply Job::cancel under the lock")
    }

    async fn claim(
        &self,
        queue: &QueueName,
        worker: &WorkerId,
        limit: ClaimLimit,
        lease: Duration,
    ) -> Result<Claimed, Error> {
        todo!(
            "milestone 2: bury the queue's jobs expired for good, then claim up to limit ready jobs in claim order"
        )
    }

    async fn heartbeat(&self, id: JobId, worker: &WorkerId, lease: Duration) -> Result<Job, Error> {
        todo!("milestone 2: apply Job::heartbeat under the lock")
    }

    async fn complete(&self, id: JobId, worker: &WorkerId, result: Value) -> Result<Job, Error> {
        todo!("milestone 2: apply Job::complete under the lock")
    }

    async fn fail(&self, id: JobId, worker: &WorkerId, failure: Failure) -> Result<Job, Error> {
        todo!("milestone 2: apply Job::fail under the lock")
    }

    async fn stats(&self, queue: &QueueName) -> Result<Stats, Error> {
        todo!("milestone 2: count the queue's jobs by state")
    }

    async fn ping(&self) -> Result<(), Error> {
        todo!("milestone 2: memory is always there")
    }
}
