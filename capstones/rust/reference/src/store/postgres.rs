//! Jobs in Postgres.
//!
//! Every operation that changes a job locks its row, applies the transition
//! from [`crate::job`] in Rust, and writes the row back, in one transaction.
//! The rules therefore live in one place, and the SQL only finds, locks and
//! saves rows. A claim locks its rows with `FOR UPDATE SKIP LOCKED`, so
//! concurrent claims take different jobs without waiting for each other.
//!
//! Queries are checked at run time (`sqlx::query_as`, not `query_as!`), so
//! the crate builds without a database; `tests/store.rs` runs every query
//! against a real one.

use std::future::Future;
use std::time::Duration;

use serde_json::Value;
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use sqlx::types::Json;
use sqlx::{FromRow, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{Claimed, Enqueued, Store, now};
use crate::Error;
use crate::job::{Failure, Job, JobId, Lease, NewJob, Payload, State, StateName, Stats};
use crate::rules::{ClaimLimit, MaxAttempts, Priority, QueueName, WorkerId};

/// Connections in the pool: enough for a few dozen requests in flight, well
/// under Postgres's default `max_connections` of 100.
const POOL_SIZE: u32 = 16;

/// The longest that applying migrations may take: longer than an ordinary
/// query, since a migration may rewrite a table.
const MIGRATE_TIMEOUT: Duration = Duration::from_secs(60);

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
        // The client gives up on a query after `timeout`; the server should
        // too, rather than finish work nobody is waiting for.
        let options = options.options([("statement_timeout", config.timeout.as_millis())]);
        let pool = PgPoolOptions::new()
            .max_connections(POOL_SIZE)
            .acquire_timeout(config.timeout)
            .connect_lazy_with(options);
        let store = PgStore { pool, config };
        store.ping().await?;
        Ok(store)
    }

    /// Applies the migrations in `migrations/` that the database has not seen.
    /// It is safe to run from several processes at once: sqlx takes an
    /// advisory lock.
    pub async fn migrate(&self) -> Result<(), Error> {
        let migrate = sqlx::migrate!("./migrations").run(&self.pool);
        match tokio::time::timeout(MIGRATE_TIMEOUT, migrate).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(Error::Internal(Box::new(e))),
            Err(elapsed) => Err(Error::Unavailable(Box::new(elapsed))),
        }
    }

    /// Closes every connection, waiting for those in use to be returned.
    pub async fn close(&self) {
        self.pool.close().await;
    }

    /// Runs one operation under the store's timeout.
    ///
    /// When the timeout fires, `op` is dropped wherever it is waiting. That is
    /// safe because every operation that writes does so in a transaction:
    /// a dropped `Transaction` that was not committed rolls back, so the
    /// operation either happened entirely or not at all. (If the drop comes
    /// after `COMMIT` was sent, the change is made and the caller is told it
    /// failed; for a claim, the jobs then wait out their lease and are claimed
    /// again, which at-least-once delivery allows.)
    async fn timed<T>(&self, op: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
        tokio::time::timeout(self.config.timeout, op)
            .await
            .map_err(|elapsed| Error::Unavailable(Box::new(elapsed)))?
    }

    /// Applies a transition to job `id` under a row lock. Only one worker
    /// holds a job, so the lock is rarely contended, and never for long.
    async fn update(
        &self,
        id: JobId,
        transition: impl FnOnce(&mut Job, OffsetDateTime) -> Result<(), Error> + Send,
    ) -> Result<Job, Error> {
        self.timed(async {
            let mut tx = self.pool.begin().await.map_err(db)?;
            let row: Option<JobRow> = sqlx::query_as(LOCK_ONE)
                .bind(id.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?;
            let mut job = Job::try_from(row.ok_or(Error::NotFound(id))?)?;
            // A refused transition returns here; dropping `tx` rolls back.
            transition(&mut job, now())?;
            save(&mut tx, [&job]).await?;
            tx.commit().await.map_err(db)?;
            Ok(job)
        })
        .await
    }
}

/// The columns of a job, as `JobRow` names them. A macro rather than a
/// `const`, so that `concat!` can build each query as one `&'static str`
/// (sqlx 0.9 takes only static SQL, so that values go in as parameters).
macro_rules! job_columns {
    () => {
        "id, queue, state, payload, result, last_error, attempt, max_attempts, priority, \
         run_at, lease_expires_at, worker, created_at, updated_at"
    };
}

const INSERT: &str = concat!(
    "INSERT INTO jobs (id, queue, state, payload, attempt, max_attempts, priority, \
                       run_at, created_at, updated_at, idempotency_key, fingerprint)
     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
     ON CONFLICT (queue, idempotency_key) DO NOTHING
     RETURNING ",
    job_columns!()
);

const SELECT_BY_KEY: &str = concat!(
    "SELECT ",
    job_columns!(),
    ", fingerprint FROM jobs WHERE queue = $1 AND idempotency_key = $2"
);

const SELECT_ONE: &str = concat!("SELECT ", job_columns!(), " FROM jobs WHERE id = $1");

const LOCK_ONE: &str = concat!(
    "SELECT ",
    job_columns!(),
    " FROM jobs WHERE id = $1 FOR UPDATE"
);

const LOCK_EXPIRED: &str = concat!(
    "SELECT ",
    job_columns!(),
    " FROM jobs
     WHERE queue = $1 AND state = 'running' AND lease_expires_at <= $2 AND attempt >= max_attempts
     FOR UPDATE SKIP LOCKED"
);

const LOCK_READY: &str = concat!(
    "SELECT ",
    job_columns!(),
    " FROM jobs
     WHERE queue = $1
       AND (   (state = 'queued' AND run_at <= $2)
            OR (state = 'running' AND lease_expires_at <= $2 AND attempt < max_attempts))
     ORDER BY priority DESC, run_at, created_at, id
     LIMIT $3
     FOR UPDATE SKIP LOCKED"
);

/// Writes back what a transition can change, for any number of jobs in one
/// statement: each parameter is an array with one element per job.
const SAVE: &str = "
    UPDATE jobs SET state = v.state, result = v.result, last_error = v.last_error,
        attempt = v.attempt, run_at = v.run_at, lease_expires_at = v.lease_expires_at,
        worker = v.worker, updated_at = v.updated_at
    FROM UNNEST($1::uuid[], $2::text[], $3::jsonb[], $4::text[], $5::bigint[],
                $6::timestamptz[], $7::timestamptz[], $8::text[], $9::timestamptz[])
        AS v(id, state, result, last_error, attempt, run_at, lease_expires_at, worker, updated_at)
    WHERE jobs.id = v.id";

const STATS: &str = "SELECT state, count(*) FROM jobs WHERE queue = $1 GROUP BY state";

impl Store for PgStore {
    async fn enqueue(&self, new: NewJob) -> Result<Enqueued, Error> {
        let idempotency = new.idempotency.clone();
        let job = Job::new(JobId::new(), new, now());
        self.timed(async {
            // With the key taken, the insert does nothing (after waiting for a
            // concurrent insert of the key to commit or roll back) and returns
            // no row: the job is then the one that holds the key.
            let inserted: Option<JobRow> = sqlx::query_as(INSERT)
                .bind(job.id.as_uuid())
                .bind(job.queue.as_str())
                .bind(job.state.name().as_str())
                .bind(Json(&job.payload))
                .bind(i64::from(job.attempt))
                .bind(i64::from(job.max_attempts))
                .bind(i64::from(job.priority))
                .bind(job.run_at)
                .bind(job.created_at)
                .bind(job.updated_at)
                .bind(idempotency.as_ref().map(|i| i.key.as_str()))
                .bind(idempotency.as_ref().map(|i| &i.fingerprint[..]))
                .fetch_optional(&self.pool)
                .await
                .map_err(db)?;
            if let Some(row) = inserted {
                return Ok(Enqueued::Created(row.try_into()?));
            }
            let Some(idempotency) = idempotency else {
                return Err(corrupt("an insert without an idempotency key conflicted"));
            };
            let existing: KeyedRow = sqlx::query_as(SELECT_BY_KEY)
                .bind(job.queue.as_str())
                .bind(idempotency.key.as_str())
                .fetch_one(&self.pool)
                .await
                .map_err(db)?;
            if existing.fingerprint != idempotency.fingerprint {
                return Err(Error::IdempotencyConflict {
                    key: idempotency.key,
                });
            }
            Ok(Enqueued::Existing(existing.job.try_into()?))
        })
        .await
    }

    async fn get(&self, id: JobId) -> Result<Job, Error> {
        self.timed(async {
            let row: Option<JobRow> = sqlx::query_as(SELECT_ONE)
                .bind(id.as_uuid())
                .fetch_optional(&self.pool)
                .await
                .map_err(db)?;
            row.ok_or(Error::NotFound(id))?.try_into()
        })
        .await
    }

    async fn cancel(&self, id: JobId) -> Result<Job, Error> {
        self.update(id, Job::cancel).await
    }

    async fn claim(
        &self,
        queue: &QueueName,
        worker: &WorkerId,
        limit: ClaimLimit,
        lease: Duration,
    ) -> Result<Claimed, Error> {
        let now = now();
        self.timed(async {
            let mut tx = self.pool.begin().await.map_err(db)?;
            let expired: Vec<JobRow> = sqlx::query_as(LOCK_EXPIRED)
                .bind(queue.as_str())
                .bind(now)
                .fetch_all(&mut *tx)
                .await
                .map_err(db)?;
            let ready: Vec<JobRow> = sqlx::query_as(LOCK_READY)
                .bind(queue.as_str())
                .bind(now)
                .bind(i64::from(limit))
                .fetch_all(&mut *tx)
                .await
                .map_err(db)?;
            let mut claimed = Claimed {
                jobs: ready
                    .into_iter()
                    .map(Job::try_from)
                    .collect::<Result<_, _>>()?,
                expired: expired
                    .into_iter()
                    .map(Job::try_from)
                    .collect::<Result<_, _>>()?,
            };
            if claimed.jobs.is_empty() && claimed.expired.is_empty() {
                return Ok(claimed); // dropping `tx` ends the read-only transaction
            }
            for job in &mut claimed.expired {
                job.expire(now);
            }
            for job in &mut claimed.jobs {
                job.claim(worker.clone(), lease, now);
            }
            save(&mut tx, claimed.expired.iter().chain(&claimed.jobs)).await?;
            tx.commit().await.map_err(db)?;
            Ok(claimed)
        })
        .await
    }

    async fn heartbeat(&self, id: JobId, worker: &WorkerId, lease: Duration) -> Result<Job, Error> {
        self.update(id, |job, now| job.heartbeat(worker, lease, now))
            .await
    }

    async fn complete(&self, id: JobId, worker: &WorkerId, result: Value) -> Result<Job, Error> {
        self.update(id, |job, now| job.complete(worker, result, now))
            .await
    }

    async fn fail(&self, id: JobId, worker: &WorkerId, failure: Failure) -> Result<Job, Error> {
        let base = self.config.backoff_base;
        self.update(id, |job, now| job.fail(worker, failure, base, now))
            .await
    }

    async fn stats(&self, queue: &QueueName) -> Result<Stats, Error> {
        self.timed(async {
            let counts: Vec<(String, i64)> = sqlx::query_as(STATS)
                .bind(queue.as_str())
                .fetch_all(&self.pool)
                .await
                .map_err(db)?;
            let mut stats = Stats::default();
            for (name, n) in counts {
                let name: StateName = name.parse().map_err(|e| Error::Internal(Box::new(e)))?;
                stats.add(name, n.try_into().map_err(|_| corrupt("a negative count"))?);
            }
            Ok(stats)
        })
        .await
    }

    async fn ping(&self) -> Result<(), Error> {
        self.timed(async {
            sqlx::query("SELECT 1")
                .execute(&self.pool)
                .await
                .map_err(db)?;
            Ok(())
        })
        .await
    }
}

/// Writes `jobs` back in one statement.
async fn save<'a>(
    tx: &mut Transaction<'_, Postgres>,
    jobs: impl IntoIterator<Item = &'a Job>,
) -> Result<(), Error> {
    let (mut ids, mut states, mut results, mut last_errors, mut attempts) =
        (vec![], vec![], vec![], vec![], vec![]);
    let (mut run_ats, mut lease_expiries, mut workers, mut updated_ats) =
        (vec![], vec![], vec![], vec![]);
    for job in jobs {
        ids.push(job.id.as_uuid());
        states.push(job.state.name().as_str());
        results.push(match &job.state {
            // A null result is stored as SQL NULL, like no result.
            State::Succeeded { result } if !result.is_null() => Some(result.clone()),
            _ => None,
        });
        last_errors.push(job.last_error.as_deref());
        attempts.push(i64::from(job.attempt));
        run_ats.push(job.run_at);
        lease_expiries.push(job.lease().map(|l| l.expires_at));
        workers.push(job.lease().map(|l| l.worker.as_str()));
        updated_ats.push(job.updated_at);
    }
    sqlx::query(SAVE)
        .bind(ids)
        .bind(states)
        .bind(results)
        .bind(last_errors)
        .bind(attempts)
        .bind(run_ats)
        .bind(lease_expiries)
        .bind(workers)
        .bind(updated_ats)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}

/// A row of the jobs table, as Postgres types it.
#[derive(FromRow)]
struct JobRow {
    id: Uuid,
    queue: String,
    state: String,
    payload: Json<Payload>,
    result: Option<Value>,
    last_error: Option<String>,
    attempt: i32,
    max_attempts: i32,
    priority: i32,
    run_at: OffsetDateTime,
    lease_expires_at: Option<OffsetDateTime>,
    worker: Option<String>,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

/// A job's row and its idempotency fingerprint.
#[derive(FromRow)]
struct KeyedRow {
    #[sqlx(flatten)]
    job: JobRow,
    fingerprint: Vec<u8>,
}

impl TryFrom<JobRow> for Job {
    type Error = Error;

    /// Reads a row back into a job. The table's CHECKs make most of these
    /// errors impossible; a row that slips past them is a bug, reported as
    /// such rather than shown to a client.
    fn try_from(row: JobRow) -> Result<Job, Error> {
        let state = match (row.state.as_str(), row.worker, row.lease_expires_at) {
            ("running", Some(worker), Some(expires_at)) => State::Running(Lease {
                worker: worker.try_into().map_err(|_| corrupt("a worker name"))?,
                expires_at,
            }),
            ("queued", None, None) => State::Queued,
            ("succeeded", None, None) => State::Succeeded {
                result: row.result.unwrap_or(Value::Null),
            },
            ("dead", None, None) => State::Dead,
            ("cancelled", None, None) => State::Cancelled,
            _ => return Err(corrupt("a state and its lease")),
        };
        Ok(Job {
            id: row.id.into(),
            queue: row.queue.try_into().map_err(|_| corrupt("a queue name"))?,
            state,
            payload: row.payload.0,
            last_error: row.last_error,
            attempt: row.attempt.try_into().map_err(|_| corrupt("an attempt"))?,
            max_attempts: MaxAttempts::try_from(i64::from(row.max_attempts))
                .map_err(|_| corrupt("max_attempts"))?,
            priority: Priority::try_from(i64::from(row.priority))
                .map_err(|_| corrupt("a priority"))?,
            run_at: row.run_at,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

/// A row the rules forbid.
#[derive(Debug, thiserror::Error)]
#[error("the database holds an invalid job: {0}")]
struct CorruptRow(&'static str);

fn corrupt(what: &'static str) -> Error {
    Error::Internal(Box::new(CorruptRow(what)))
}

/// Classifies a database error: a client's error, a timeout, or a failure.
fn db(e: sqlx::Error) -> Error {
    match &e {
        sqlx::Error::PoolTimedOut => Error::Unavailable(Box::new(e)),
        sqlx::Error::Database(d) => match d.code().as_deref() {
            // query_canceled: the server's statement_timeout fired first.
            Some("57014") => Error::Unavailable(Box::new(e)),
            // untranslatable_character: jsonb cannot hold \u0000, which JSON
            // allows. The client sent it, so it is the client's error.
            Some("22P05") => Error::invalid("body", "JSON strings must not contain \\u0000"),
            _ => Error::Internal(Box::new(e)),
        },
        _ => Error::Internal(Box::new(e)),
    }
}
