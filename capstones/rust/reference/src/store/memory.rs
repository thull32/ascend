//! Jobs in memory, behind one mutex. Nothing survives the process.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::Value;
use time::OffsetDateTime;

use super::{Claimed, Enqueued, Store, now};
use crate::Error;
use crate::job::{Failure, Job, JobId, NewJob, Stats};
use crate::rules::{ClaimLimit, IdempotencyKey, QueueName, WorkerId};

/// An in-memory [`Store`]: the store of milestone 2, and a fake for tests.
///
/// The lock is a `std::sync::Mutex`, not Tokio's: it is never held across an
/// `.await` (no method awaits anything), so a blocking lock is both correct
/// and cheaper.
#[derive(Debug)]
pub struct MemoryStore {
    backoff_base: Duration,
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    jobs: HashMap<JobId, Job>,
    /// Idempotency keys by (queue, key): the fingerprint of the request that
    /// first used the key, and the job it created.
    keys: HashMap<(QueueName, IdempotencyKey), ([u8; 32], JobId)>,
}

impl MemoryStore {
    /// An empty store that backs failed jobs off from `backoff_base`.
    #[must_use]
    pub fn new(backoff_base: Duration) -> Self {
        MemoryStore {
            backoff_base,
            inner: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic while the lock was held leaves at worst one job half
        // changed; refusing every later request would be worse.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Applies a transition to job `id`. A transition that refuses leaves the
    /// job as it was, so a refused request changes nothing.
    fn update(
        &self,
        id: JobId,
        transition: impl FnOnce(&mut Job, OffsetDateTime) -> Result<(), Error>,
    ) -> Result<Job, Error> {
        let mut inner = self.lock();
        let job = inner.jobs.get_mut(&id).ok_or(Error::NotFound(id))?;
        transition(job, now())?;
        Ok(job.clone())
    }
}

// Nothing here waits, so no method awaits anything; they are `async fn`
// because the trait is async, and to read like `PgStore`'s.
#[allow(clippy::unused_async_trait_impl)]
impl Store for MemoryStore {
    async fn enqueue(&self, new: NewJob) -> Result<Enqueued, Error> {
        let mut inner = self.lock();
        let key = new
            .idempotency
            .as_ref()
            .map(|i| ((new.queue.clone(), i.key.clone()), i.fingerprint));
        if let Some((key, fingerprint)) = &key
            && let Some(&(first, id)) = inner.keys.get(key)
        {
            if first != *fingerprint {
                return Err(Error::IdempotencyConflict { key: key.1.clone() });
            }
            // Neither keys nor jobs are ever removed, so the job is there.
            let job = inner.jobs.get(&id).ok_or(Error::NotFound(id))?;
            return Ok(Enqueued::Existing(job.clone()));
        }
        let job = Job::new(JobId::new(), new, now());
        if let Some((key, fingerprint)) = key {
            inner.keys.insert(key, (fingerprint, job.id));
        }
        inner.jobs.insert(job.id, job.clone());
        Ok(Enqueued::Created(job))
    }

    async fn get(&self, id: JobId) -> Result<Job, Error> {
        self.lock()
            .jobs
            .get(&id)
            .cloned()
            .ok_or(Error::NotFound(id))
    }

    async fn cancel(&self, id: JobId) -> Result<Job, Error> {
        self.update(id, Job::cancel)
    }

    async fn claim(
        &self,
        queue: &QueueName,
        worker: &WorkerId,
        limit: ClaimLimit,
        lease: Duration,
    ) -> Result<Claimed, Error> {
        let now = now();
        let mut inner = self.lock();
        let mut claimed = Claimed::default();
        let mut ready = Vec::new();
        for job in inner.jobs.values_mut().filter(|job| job.queue == *queue) {
            if job.is_expired_for_good(now) {
                job.expire(now);
                claimed.expired.push(job.clone());
            } else if job.is_ready(now) {
                ready.push(job);
            }
        }
        ready.sort_by(|a, b| a.claim_order(b));
        for job in ready.into_iter().take(limit.into()) {
            job.claim(worker.clone(), lease, now);
            claimed.jobs.push(job.clone());
        }
        Ok(claimed)
    }

    async fn heartbeat(&self, id: JobId, worker: &WorkerId, lease: Duration) -> Result<Job, Error> {
        self.update(id, |job, now| job.heartbeat(worker, lease, now))
    }

    async fn complete(&self, id: JobId, worker: &WorkerId, result: Value) -> Result<Job, Error> {
        self.update(id, |job, now| job.complete(worker, result, now))
    }

    async fn fail(&self, id: JobId, worker: &WorkerId, failure: Failure) -> Result<Job, Error> {
        self.update(id, |job, now| {
            job.fail(worker, failure, self.backoff_base, now)
        })
    }

    async fn stats(&self, queue: &QueueName) -> Result<Stats, Error> {
        let mut stats = Stats::default();
        for job in self.lock().jobs.values().filter(|job| job.queue == *queue) {
            stats.add(job.state.name(), 1);
        }
        Ok(stats)
    }

    async fn ping(&self) -> Result<(), Error> {
        Ok(())
    }
}
