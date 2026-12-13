//! Jobs in Postgres.
//!
//! Milestone 3. The shape that keeps the rules in one place: every operation
//! that changes a job locks its row (`SELECT ... FOR UPDATE`), applies the
//! transition from `crate::job` in Rust, and writes the row back, in one
//! transaction. A claim locks its rows with `FOR UPDATE SKIP LOCKED`, so that
//! concurrent claims take different jobs without waiting for each other.
//! Every operation runs under the configured timeout. Decide, and say in a
//! comment, why dropping an operation part-way (when its timeout fires, or a
//! client disconnects) leaves the database consistent.

use std::time::Duration;

use serde_json::Value;
use sqlx::postgres::{PgConnectOptions, PgPool};

use super::{Claimed, Enqueued, Store};
use crate::Error;
use crate::job::{Failure, Job, JobId, NewJob, Stats};
use crate::rules::{ClaimLimit, QueueName, WorkerId};

/// How a [`PgStore`] behaves.
#[derive(Debug, Clone, Copy)]
pub struct PgStoreConfig {
    /// The base of the backoff after a failed attempt.
    pub backoff_base: Duration,
    /// The most any one operation may take, waiting for a connection
    /// included. Past it the operation is [`Error::Unavailable`].
    pub timeout: Duration,
}

/// A [`Store`] on Postgres. Cloning it is cheap and shares the pool.
#[derive(Debug, Clone)]
pub struct PgStore {
    pool: PgPool,
    config: PgStoreConfig,
}

impl PgStore {
    /// Opens a pool of connections to the database and checks that it
    /// answers, within the configured timeout.
    pub async fn connect(options: PgConnectOptions, config: PgStoreConfig) -> Result<Self, Error> {
        todo!(
            "milestone 3: a pool whose every wait is bounded by config.timeout, then a check that the database answers"
        )
    }

    /// Applies the migrations in `migrations/` that the database has not seen.
    pub async fn migrate(&self) -> Result<(), Error> {
        todo!("milestone 3: sqlx::migrate!(\"./migrations\"), under a timeout of its own")
    }

    /// Closes every connection, waiting for those in use to be returned.
    pub async fn close(&self) {
        todo!("milestone 4: close the pool")
    }
}

impl Store for PgStore {
    async fn enqueue(&self, new: NewJob) -> Result<Enqueued, Error> {
        todo!(
            "milestone 3: INSERT ... ON CONFLICT (queue, idempotency_key) DO NOTHING, then the key's job if nothing was inserted"
        )
    }

    async fn get(&self, id: JobId) -> Result<Job, Error> {
        todo!("milestone 3: SELECT the row, or Error::NotFound")
    }

    async fn cancel(&self, id: JobId) -> Result<Job, Error> {
        todo!("milestone 3: lock the row, apply Job::cancel, save, commit")
    }

    async fn claim(
        &self,
        queue: &QueueName,
        worker: &WorkerId,
        limit: ClaimLimit,
        lease: Duration,
    ) -> Result<Claimed, Error> {
        todo!(
            "milestone 3: in one transaction, lock expired-for-good and ready rows with FOR UPDATE SKIP LOCKED, apply the transitions, save"
        )
    }

    async fn heartbeat(&self, id: JobId, worker: &WorkerId, lease: Duration) -> Result<Job, Error> {
        todo!("milestone 3: lock the row, apply Job::heartbeat, save, commit")
    }

    async fn complete(&self, id: JobId, worker: &WorkerId, result: Value) -> Result<Job, Error> {
        todo!("milestone 3: lock the row, apply Job::complete, save, commit")
    }

    async fn fail(&self, id: JobId, worker: &WorkerId, failure: Failure) -> Result<Job, Error> {
        todo!("milestone 3: lock the row, apply Job::fail, save, commit")
    }

    async fn stats(&self, queue: &QueueName) -> Result<Stats, Error> {
        todo!("milestone 3: SELECT state, count(*) ... GROUP BY state")
    }

    async fn ping(&self) -> Result<(), Error> {
        todo!("milestone 3: SELECT 1, under the timeout")
    }
}
