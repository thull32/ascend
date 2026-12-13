//! The contract of `Store`, held against both stores.
//!
//! Each test is a generic function over any `Store`; the `contract!` macro
//! instantiates every one of them for a store. The memory store always runs.
//! The Postgres store runs against the database at `DATABASE_URL`, which it
//! migrates; without `DATABASE_URL` its tests pass after printing that they
//! skipped. Every test uses queues of its own, so the database may hold other
//! data and the tests may run in parallel.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashSet;
use std::io::Write as _;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use jobq::Error;
use jobq::job::{Failure, Idempotency, Job, JobId, LEASE_EXPIRED, NewJob, Payload, State, Stats};
use jobq::rules::{ClaimLimit, IdempotencyKey, MaxAttempts, Priority, QueueName, WorkerId};
use jobq::store::{Claimed, Enqueued, MemoryStore, PgStore, PgStoreConfig, Store};
use serde_json::{Value, json};
use sqlx::postgres::PgConnectOptions;
use time::OffsetDateTime;
use time::macros::datetime;

const BACKOFF: Duration = Duration::from_millis(10);
const MINUTE: Duration = Duration::from_secs(60);

/// Instantiates every contract test for one store. `$make` is an async
/// expression giving `Option<store>`: `None` skips the test.
macro_rules! contract {
    ($name:ident, $make:expr) => {
        mod $name {
            use super::*;

            contract!(@tests $make;
                enqueue_and_get, idempotency, concurrent_idempotency, cancel, claim_order,
                lease_expiry, lifecycle, concurrent_claims, stats);
        }
    };
    (@tests $make:expr; $($test:ident),*) => {
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            async fn $test() {
                if let Some(store) = $make.await {
                    super::$test(Arc::new(store)).await;
                }
            }
        )*
    };
}

contract!(memory, async { Some(MemoryStore::new(BACKOFF)) });
contract!(postgres, postgres());

/// A migrated store on `DATABASE_URL`, or `None` if it is not set.
async fn postgres() -> Option<PgStore> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        // Straight to stderr: the test harness captures `eprintln!`, and a
        // skip should be seen.
        let _ = writeln!(
            std::io::stderr(),
            "skipped: the Postgres store's contract tests need DATABASE_URL"
        );
        return None;
    };
    let options = PgConnectOptions::from_str(&url).expect("DATABASE_URL is a Postgres URL");
    let config = PgStoreConfig {
        backoff_base: BACKOFF,
        timeout: Duration::from_secs(5),
    };
    let store = PgStore::connect(options, config).await.expect("connecting");
    store.migrate().await.expect("migrating");
    store.migrate().await.expect("migrating is idempotent");
    Some(store)
}

fn queue() -> QueueName {
    format!("storetest-{}", JobId::new().as_uuid().simple())
        .parse()
        .unwrap()
}

fn worker(name: &str) -> WorkerId {
    name.parse().unwrap()
}

fn new_job(queue: &QueueName) -> NewJob {
    NewJob {
        queue: queue.clone(),
        payload: Payload::new(),
        run_at: None,
        max_attempts: MaxAttempts::default(),
        priority: Priority::default(),
        idempotency: None,
    }
}

async fn enqueue<S: Store>(store: &S, new: NewJob) -> Job {
    match store.enqueue(new).await.unwrap() {
        Enqueued::Created(job) => job,
        Enqueued::Existing(job) => panic!("enqueue found an existing job: {job:?}"),
    }
}

async fn claim<S: Store>(
    store: &S,
    queue: &QueueName,
    by: &str,
    limit: i64,
    lease: Duration,
) -> Claimed {
    let limit = ClaimLimit::try_from(limit).unwrap();
    store.claim(queue, &worker(by), limit, lease).await.unwrap()
}

fn ids(jobs: &[Job]) -> Vec<JobId> {
    jobs.iter().map(|j| j.id).collect()
}

fn is_whole_micros(t: OffsetDateTime) -> bool {
    t.nanosecond().is_multiple_of(1000)
}

async fn enqueue_and_get<S: Store>(store: Arc<S>) {
    let payload: Payload = serde_json::from_value(
        json!({"to": "ada@example.com", "n": [1, 2], "big": 123_456_789_012_345_678_901_234_567_890_u128}),
    )
    .unwrap();
    let new = NewJob {
        payload,
        run_at: Some(datetime!(2026-03-01 12:00:00.123456 UTC)),
        max_attempts: MaxAttempts::try_from(3).unwrap(),
        priority: Priority::try_from(7).unwrap(),
        ..new_job(&queue())
    };
    let job = enqueue(&*store, new.clone()).await;
    assert_eq!(
        job,
        Job::new(job.id, new, job.created_at),
        "enqueue makes the job the rules say"
    );
    assert!(
        is_whole_micros(job.created_at),
        "times are whole microseconds"
    );
    assert_eq!(
        store.get(job.id).await.unwrap(),
        job,
        "get returns what enqueue did"
    );
    let unknown = JobId::new();
    assert!(matches!(store.get(unknown).await, Err(Error::NotFound(id)) if id == unknown));
}

async fn idempotency<S: Store>(store: Arc<S>) {
    let q = queue();
    let keyed = |fingerprint: u8, queue: &QueueName| NewJob {
        idempotency: Some(Idempotency {
            key: IdempotencyKey::from_header(b"order-17").unwrap().unwrap(),
            fingerprint: [fingerprint; 32],
        }),
        ..new_job(queue)
    };
    let first = enqueue(&*store, keyed(1, &q)).await;
    match store.enqueue(keyed(1, &q)).await.unwrap() {
        Enqueued::Existing(again) => assert_eq!(again, first),
        Enqueued::Created(_) => panic!("a repeat with the same key and fingerprint created a job"),
    }
    assert!(matches!(
        store.enqueue(keyed(2, &q)).await,
        Err(Error::IdempotencyConflict { .. })
    ));
    let elsewhere = enqueue(&*store, keyed(1, &queue())).await;
    assert_ne!(elsewhere.id, first.id, "keys are scoped to the queue");
}

async fn concurrent_idempotency<S: Store>(store: Arc<S>) {
    let new = NewJob {
        idempotency: Some(Idempotency {
            key: IdempotencyKey::from_header(b"k").unwrap().unwrap(),
            fingerprint: [7; 32],
        }),
        ..new_job(&queue())
    };
    let mut set = tokio::task::JoinSet::new();
    for _ in 0..16 {
        let (store, new) = (store.clone(), new.clone());
        set.spawn(async move { store.enqueue(new).await.unwrap() });
    }
    let outcomes = set.join_all().await;
    let created = outcomes
        .iter()
        .filter(|o| matches!(o, Enqueued::Created(_)))
        .count();
    assert_eq!(
        created, 1,
        "of 16 concurrent enqueues with one key, one creates"
    );
    let ids: HashSet<_> = outcomes
        .iter()
        .map(|(Enqueued::Created(j) | Enqueued::Existing(j))| j.id)
        .collect();
    assert_eq!(ids.len(), 1, "and they all return the same job");
}

async fn cancel<S: Store>(store: Arc<S>) {
    let q = queue();
    let job = enqueue(&*store, new_job(&q)).await;
    let cancelled = store.cancel(job.id).await.unwrap();
    assert_eq!(cancelled.state, State::Cancelled);
    assert!(matches!(
        store.cancel(job.id).await,
        Err(Error::NotCancellable { .. })
    ));
    assert!(matches!(
        store.cancel(JobId::new()).await,
        Err(Error::NotFound(_))
    ));
    assert!(claim(&*store, &q, "w", 10, MINUTE).await.jobs.is_empty());
}

async fn claim_order<S: Store>(store: Arc<S>) {
    let q = queue();
    let past = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap() - Duration::from_secs(3600);
    let at = |priority: i64, run_at: OffsetDateTime| NewJob {
        priority: Priority::try_from(priority).unwrap(),
        run_at: Some(run_at),
        ..new_job(&q)
    };
    // Enqueued out of order; listed below in claim order.
    let low = enqueue(&*store, at(-5, past)).await;
    let late = enqueue(&*store, at(0, past + MINUTE)).await;
    let first = enqueue(&*store, at(0, past)).await;
    let second = enqueue(&*store, at(0, past)).await; // same priority and run_at, created later
    let high = enqueue(&*store, at(10, past + MINUTE * 2)).await;
    enqueue(&*store, at(100, past + MINUTE * 120)).await; // not due

    let claimed = claim(&*store, &q, "w", 4, MINUTE).await;
    assert_eq!(ids(&claimed.jobs), ids(&[high, first, second, late]));
    let claimed = claim(&*store, &q, "w", 4, MINUTE).await;
    assert_eq!(ids(&claimed.jobs), ids(&[low]));
}

async fn lease_expiry<S: Store>(store: Arc<S>) {
    let q = queue();
    let lease = Duration::from_millis(100);
    let job = enqueue(
        &*store,
        NewJob {
            max_attempts: MaxAttempts::try_from(2).unwrap(),
            ..new_job(&q)
        },
    )
    .await;
    claim(&*store, &q, "w1", 1, lease).await;
    tokio::time::sleep(lease).await;
    let lost = |r: Result<Job, Error>| matches!(r, Err(Error::LeaseLost { .. }));
    assert!(
        lost(store.heartbeat(job.id, &worker("w1"), lease).await),
        "heartbeat after expiry"
    );
    assert!(
        lost(store.complete(job.id, &worker("w1"), Value::Null).await),
        "complete after expiry"
    );

    let claimed = claim(&*store, &q, "w2", 1, lease).await;
    let again = &claimed.jobs[..];
    assert_eq!(ids(again), [job.id], "an expired lease is claimed again");
    assert_eq!(again[0].attempt, 2);
    assert_eq!(again[0].last_error.as_deref(), Some(LEASE_EXPIRED));
    assert_eq!(again[0].lease().map(|l| l.worker.as_str()), Some("w2"));

    tokio::time::sleep(lease).await;
    let claimed = claim(&*store, &q, "w3", 1, lease).await;
    assert!(
        claimed.jobs.is_empty(),
        "the last attempt's expired lease is not handed out"
    );
    assert_eq!(ids(&claimed.expired), [job.id], "it is buried instead");
    let dead = &claimed.expired[0];
    assert_eq!(dead.state, State::Dead);
    assert_eq!(dead.last_error.as_deref(), Some(LEASE_EXPIRED));
    assert_eq!(store.get(job.id).await.unwrap(), *dead);
}

/// Takes a job through heartbeat, a failure with retry and completion,
/// checking each step against the rules of `jobq::job` applied by hand.
async fn lifecycle<S: Store>(store: Arc<S>) {
    let q = queue();
    let job = enqueue(&*store, new_job(&q)).await;
    let claimed = claim(&*store, &q, "w1", 1, MINUTE).await;
    let mut want = job.clone();
    want.claim(worker("w1"), MINUTE, claimed.jobs[0].updated_at);
    assert_eq!(claimed.jobs, [want.clone()]);

    let other = store.heartbeat(job.id, &worker("w2"), MINUTE).await;
    assert!(
        matches!(other, Err(Error::LeaseLost { .. })),
        "a heartbeat by another worker"
    );

    let got = store
        .heartbeat(job.id, &worker("w1"), MINUTE * 2)
        .await
        .unwrap();
    want.heartbeat(&worker("w1"), MINUTE * 2, got.updated_at)
        .unwrap();
    assert_eq!(got, want);

    let failure = Failure::Retryable("smtp timeout".into());
    let got = store
        .fail(job.id, &worker("w1"), failure.clone())
        .await
        .unwrap();
    want.fail(&worker("w1"), failure, BACKOFF, got.updated_at)
        .unwrap();
    assert_eq!(got, want);
    assert!(matches!(
        store.complete(job.id, &worker("w1"), Value::Null).await,
        Err(Error::LeaseLost { .. })
    ));

    // Past the backoff (a negative wait is no wait).
    tokio::time::sleep(
        Duration::try_from(got.run_at - OffsetDateTime::now_utc()).unwrap_or_default(),
    )
    .await;
    let claimed = claim(&*store, &q, "w2", 1, MINUTE).await;
    assert_eq!(
        ids(&claimed.jobs),
        [job.id],
        "claimed again after the backoff"
    );
    want.claim(worker("w2"), MINUTE, claimed.jobs[0].updated_at);
    let got = store
        .complete(job.id, &worker("w2"), json!({"sent": true}))
        .await
        .unwrap();
    want.complete(&worker("w2"), json!({"sent": true}), got.updated_at)
        .unwrap();
    assert_eq!(got, want);
    assert_eq!(store.get(job.id).await.unwrap(), want);

    let unknown = store
        .fail(JobId::new(), &worker("w2"), Failure::Permanent("x".into()))
        .await;
    assert!(matches!(unknown, Err(Error::NotFound(_))));
}

/// What concurrent claims can be seen to do from their results: no job goes to
/// two of them, and none comes back short while enough jobs are ready. Whether
/// a claim waited for another's row locks cannot be told from results
/// (Postgres refills a `LIMIT` after a lock wait, so plain `FOR UPDATE` also
/// returns full batches): the conformance suite's m3 `SkipLockedTest` checks it.
async fn concurrent_claims<S: Store>(store: Arc<S>) {
    const CLAIMERS: usize = 8;
    const LIMIT: usize = 5;
    const ROUNDS: usize = 4;
    let q = queue();
    for _ in 0..CLAIMERS * LIMIT * ROUNDS {
        enqueue(&*store, new_job(&q)).await;
    }
    let mut seen = HashSet::new();
    for round in 0..ROUNDS {
        let barrier = Arc::new(tokio::sync::Barrier::new(CLAIMERS));
        let mut set = tokio::task::JoinSet::new();
        for i in 0..CLAIMERS {
            let (store, q, barrier) = (store.clone(), q.clone(), barrier.clone());
            set.spawn(async move {
                barrier.wait().await; // released together, so that the claims overlap
                claim(&*store, &q, &format!("w{i}"), 5, MINUTE).await.jobs
            });
        }
        for jobs in set.join_all().await {
            assert_eq!(
                jobs.len(),
                LIMIT,
                "round {round}: a claim must skip, not wait for, jobs another holds"
            );
            for job in jobs {
                assert!(
                    seen.insert(job.id),
                    "round {round}: job {} was handed out twice",
                    job.id
                );
            }
        }
    }
    assert_eq!(seen.len(), CLAIMERS * LIMIT * ROUNDS);
}

async fn stats<S: Store>(store: Arc<S>) {
    let q = queue();
    for _ in 0..4 {
        enqueue(&*store, new_job(&q)).await;
    }
    let cancelled = enqueue(&*store, new_job(&q)).await;
    store.cancel(cancelled.id).await.unwrap();
    let claimed = claim(&*store, &q, "w", 3, MINUTE).await.jobs;
    store
        .complete(claimed[0].id, &worker("w"), Value::Null)
        .await
        .unwrap();
    let failure = Failure::Permanent("boom".into());
    store
        .fail(claimed[1].id, &worker("w"), failure)
        .await
        .unwrap();
    enqueue(&*store, new_job(&queue())).await; // another queue's job counts there only

    let want = Stats {
        queued: 1,
        running: 1,
        succeeded: 1,
        dead: 1,
        cancelled: 1,
    };
    assert_eq!(store.stats(&q).await.unwrap(), want);
    assert_eq!(
        store.stats(&queue()).await.unwrap(),
        Stats::default(),
        "an empty queue"
    );
}
