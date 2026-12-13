//! A job, the rules by which it moves between states, and the order claims
//! take jobs in.
//!
//! Milestone 1: write every `todo!()` here and in `rules.rs` until
//! `cargo test --lib` passes. The types are given, because the rest of the
//! crate is written against them; whether they are the right types is part of
//! the exercise (SPEC.md's job table, and what `State` makes impossible).
//!
//! Nothing here does I/O. The stores persist jobs and the HTTP API shows
//! them, and both defer to the transitions here, so the rules are written and
//! tested once. Every transition takes `now` from its caller, which reads the
//! clock once per operation (SPEC.md, "Times").

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Error;
use crate::rules::{IdempotencyKey, MaxAttempts, Priority, QueueName, WorkerId};

/// A job's payload: always a JSON object.
pub type Payload = serde_json::Map<String, Value>;

/// The `last_error` of an attempt whose worker stopped heartbeating before it
/// reported.
pub const LEASE_EXPIRED: &str = "lease expired";

/// A job's id: a UUID, which the server chooses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(Uuid);

impl JobId {
    /// A new id. Version 7 UUIDs start with the time, so ids made one after
    /// another are close in the primary key's index.
    #[must_use]
    pub fn new() -> Self {
        JobId(Uuid::now_v7())
    }
}

impl Default for JobId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Lowercase and hyphenated, as the spec shows ids.
        self.0.hyphenated().fmt(f)
    }
}

/// The name of a state, without the data that comes with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StateName {
    /// Waiting to be claimed.
    Queued,
    /// Held by a worker.
    Running,
    /// Done.
    Succeeded,
    /// Failed for good.
    Dead,
    /// Cancelled before it ran.
    Cancelled,
}

impl StateName {
    /// Every state, in the order of SPEC.md.
    pub const ALL: [StateName; 5] = [
        StateName::Queued,
        StateName::Running,
        StateName::Succeeded,
        StateName::Dead,
        StateName::Cancelled,
    ];

    /// The name as the API and the database spell it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            StateName::Queued => "queued",
            StateName::Running => "running",
            StateName::Succeeded => "succeeded",
            StateName::Dead => "dead",
            StateName::Cancelled => "cancelled",
        }
    }

    /// Whether nothing can move a job out of this state.
    #[must_use]
    pub fn is_terminal(self) -> bool {
        todo!("milestone 1: whether nothing can move a job out of this state")
    }
}

impl FromStr for StateName {
    type Err = UnknownState;

    fn from_str(s: &str) -> Result<Self, UnknownState> {
        StateName::ALL
            .into_iter()
            .find(|state| state.as_str() == s)
            .ok_or_else(|| UnknownState(s.to_owned()))
    }
}

impl fmt::Display for StateName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A state name that is not one of the five.
#[derive(Debug, thiserror::Error)]
#[error("unknown job state {0:?}")]
pub struct UnknownState(String);

/// Where a job is in its life, with what applies only there: a running job
/// has a lease, and only a succeeded job has a result. SPEC.md has the
/// diagram.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Waiting until `run_at`, then ready to be claimed.
    Queued,
    /// Held by a worker under a lease.
    Running(Lease),
    /// Completed. `result` is what the worker reported, `Value::Null` if it
    /// reported nothing.
    Succeeded {
        /// The worker's result.
        result: Value,
    },
    /// Failed without retry, out of attempts, or its lease expired on the last
    /// attempt.
    Dead,
    /// Cancelled while queued.
    Cancelled,
}

impl State {
    /// The state's name.
    #[must_use]
    pub const fn name(&self) -> StateName {
        match self {
            State::Queued => StateName::Queued,
            State::Running(_) => StateName::Running,
            State::Succeeded { .. } => StateName::Succeeded,
            State::Dead => StateName::Dead,
            State::Cancelled => StateName::Cancelled,
        }
    }
}

/// A worker's hold on a running job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    /// Who holds it.
    pub worker: WorkerId,
    /// When it ends, unless a heartbeat extends it.
    pub expires_at: OffsetDateTime,
}

impl Lease {
    /// Whether the lease is live at `now`: `now < expires_at`.
    #[must_use]
    pub fn is_live(&self, now: OffsetDateTime) -> bool {
        todo!("milestone 1: a lease is live while now < expires_at")
    }
}

/// How a worker's attempt at a job failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Another attempt may succeed: the job is retried while it has attempts
    /// left.
    Retryable(String),
    /// Retrying cannot help: the job is dead at once.
    Permanent(String),
}

impl Failure {
    /// What went wrong.
    #[must_use]
    pub fn message(&self) -> &str {
        match self {
            Failure::Retryable(message) | Failure::Permanent(message) => message,
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

/// A job to enqueue: everything the client chooses about it, already valid.
#[derive(Debug, Clone, PartialEq)]
pub struct NewJob {
    /// The queue it goes on.
    pub queue: QueueName,
    /// What the worker gets.
    pub payload: Payload,
    /// Not claimed before this; `None` means now.
    pub run_at: Option<OffsetDateTime>,
    /// How many attempts it gets.
    pub max_attempts: MaxAttempts,
    /// Higher is claimed first.
    pub priority: Priority,
    /// Makes the enqueue safe to repeat.
    pub idempotency: Option<Idempotency>,
}

/// An idempotency key and the request that first used it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Idempotency {
    /// The key, scoped to the job's queue.
    pub key: IdempotencyKey,
    /// Identifies the request that carried the key, so that a different
    /// request reusing it is caught. The API uses the body's SHA-256.
    pub fingerprint: [u8; 32],
}

/// A job: a payload on a queue and everything the queue knows about it.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    /// The job's id.
    pub id: JobId,
    /// The queue it is on.
    pub queue: QueueName,
    /// Where it is in its life.
    pub state: State,
    /// What the worker gets.
    pub payload: Payload,
    /// The error of the most recent failed attempt. Kept through retries and
    /// success.
    pub last_error: Option<String>,
    /// How many times it has been handed to a worker.
    pub attempt: u32,
    /// How many attempts it gets.
    pub max_attempts: MaxAttempts,
    /// Higher is claimed first.
    pub priority: Priority,
    /// Not claimed before this.
    pub run_at: OffsetDateTime,
    /// When it was enqueued.
    pub created_at: OffsetDateTime,
    /// When anything about it last changed.
    pub updated_at: OffsetDateTime,
}

impl Job {
    /// A queued job made from `new`, created at `now`.
    #[must_use]
    pub fn new(id: JobId, new: NewJob, now: OffsetDateTime) -> Self {
        todo!(
            "milestone 1: a queued job, attempt 0, created and updated at now, run_at defaulting to now"
        )
    }

    /// The lease, if the job is running.
    #[must_use]
    pub fn lease(&self) -> Option<&Lease> {
        match &self.state {
            State::Running(lease) => Some(lease),
            _ => None,
        }
    }

    /// Whether the job is running on a lease that has run out.
    #[must_use]
    pub fn lease_expired(&self, now: OffsetDateTime) -> bool {
        todo!("milestone 1: running, and the lease is no longer live")
    }

    /// Whether the job may be attempted again.
    #[must_use]
    pub fn has_attempts_left(&self) -> bool {
        todo!("milestone 1: attempt < max_attempts")
    }

    /// Whether a claim may hand the job to a worker: it is queued and due, or
    /// its lease has expired and it has attempts left.
    #[must_use]
    pub fn is_ready(&self, now: OffsetDateTime) -> bool {
        todo!("milestone 1: queued and due, or running on an expired lease with attempts left")
    }

    /// Whether a claim must bury the job: its lease expired on its last
    /// attempt.
    #[must_use]
    pub fn is_expired_for_good(&self, now: OffsetDateTime) -> bool {
        todo!("milestone 1: the lease expired on the last attempt")
    }

    /// Hands the job to `worker` until `now + lease`. The caller has checked
    /// that the job [is ready](Job::is_ready). Taking a job back from an
    /// expired lease records the lost attempt.
    pub fn claim(&mut self, worker: WorkerId, lease: Duration, now: OffsetDateTime) {
        todo!(
            "milestone 1: running under a new lease, attempt + 1; taking it back from an expired lease records LEASE_EXPIRED"
        )
    }

    /// Buries a job whose lease expired on its last attempt. The caller has
    /// checked [`Job::is_expired_for_good`].
    pub fn expire(&mut self, now: OffsetDateTime) {
        todo!("milestone 1: dead, with last_error LEASE_EXPIRED")
    }

    /// Extends `worker`'s lease to `now + lease`.
    pub fn heartbeat(
        &mut self,
        worker: &WorkerId,
        lease: Duration,
        now: OffsetDateTime,
    ) -> Result<(), Error> {
        todo!(
            "milestone 1: extend a live lease held by worker to now + lease; otherwise Error::LeaseLost"
        )
    }

    /// Records that the job succeeded with `result` (`Value::Null` for none).
    pub fn complete(
        &mut self,
        worker: &WorkerId,
        result: Value,
        now: OffsetDateTime,
    ) -> Result<(), Error> {
        todo!(
            "milestone 1: succeeded with the result, if worker holds a live lease; otherwise Error::LeaseLost"
        )
    }

    /// Records that `worker`'s attempt failed. A retryable failure with
    /// attempts left queues the job again after a backoff from
    /// `backoff_base`; anything else kills it.
    pub fn fail(
        &mut self,
        worker: &WorkerId,
        failure: Failure,
        backoff_base: Duration,
        now: OffsetDateTime,
    ) -> Result<(), Error> {
        todo!(
            "milestone 1: record the error; queued again after backoff(attempt) if retryable with attempts left, else dead; Error::LeaseLost without a live lease"
        )
    }

    /// Cancels a queued job.
    pub fn cancel(&mut self, now: OffsetDateTime) -> Result<(), Error> {
        todo!("milestone 1: cancelled if queued; otherwise Error::NotCancellable")
    }

    /// Orders jobs as a claim hands them out: higher priority first, then
    /// earlier `run_at`, then earlier creation, then id, so that the order is
    /// total. It is not `Ord` for `Job` because it is one order among many,
    /// and it ignores most of the job.
    #[must_use]
    pub fn claim_order(&self, other: &Job) -> Ordering {
        todo!("milestone 1: priority descending, then run_at, then created_at, then id")
    }
}

/// A queue's jobs, counted by state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Stats {
    /// Queued jobs.
    pub queued: u64,
    /// Running jobs, including those whose lease has expired unnoticed.
    pub running: u64,
    /// Succeeded jobs.
    pub succeeded: u64,
    /// Dead jobs.
    pub dead: u64,
    /// Cancelled jobs.
    pub cancelled: u64,
}

impl Stats {
    /// Counts `n` more jobs in `state`.
    pub fn add(&mut self, state: StateName, n: u64) {
        todo!("milestone 1: add n to the count of that state")
    }
}

/// `t` with the nanoseconds below a microsecond dropped. Postgres keeps
/// microseconds, so every time is cut to that before it is used: what a store
/// returns is then what it stored, and both stores agree.
#[must_use]
pub fn to_micros(t: OffsetDateTime) -> OffsetDateTime {
    todo!("milestone 1: drop the nanoseconds below a microsecond")
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::macros::datetime;

    use super::*;

    const T0: OffsetDateTime = datetime!(2026-03-01 12:00:00 UTC);
    const MINUTE: Duration = Duration::from_secs(60);
    const BASE: Duration = Duration::from_millis(20);

    fn w(name: &str) -> WorkerId {
        name.parse().unwrap()
    }

    fn queued(max_attempts: i64) -> Job {
        let new = NewJob {
            queue: "q".parse().unwrap(),
            payload: Payload::new(),
            run_at: None,
            max_attempts: MaxAttempts::try_from(max_attempts).unwrap(),
            priority: Priority::default(),
            idempotency: None,
        };
        Job::new(JobId::new(), new, T0)
    }

    fn running(max_attempts: i64, worker: &str) -> Job {
        let mut job = queued(max_attempts);
        job.claim(w(worker), MINUTE, T0);
        job
    }

    #[test]
    fn a_new_job_is_queued_for_now() {
        let job = queued(5);
        assert_eq!(job.state, State::Queued);
        assert_eq!((job.run_at, job.created_at, job.updated_at), (T0, T0, T0));
        assert_eq!(job.attempt, 0);
        assert!(job.is_ready(T0));
        assert!(!job.is_ready(T0 - Duration::from_micros(1)));
    }

    #[test]
    fn a_job_runs_at_its_run_at() {
        let mut job = queued(5);
        job.run_at = T0 + MINUTE;
        assert!(!job.is_ready(T0));
        assert!(job.is_ready(T0 + MINUTE), "run_at <= now is ready");
    }

    #[test]
    fn claim_hands_the_job_to_a_worker() {
        let job = running(5, "w1");
        assert_eq!(
            job.state,
            State::Running(Lease {
                worker: w("w1"),
                expires_at: T0 + MINUTE
            })
        );
        assert_eq!(job.attempt, 1);
        assert_eq!(job.updated_at, T0);
        assert_eq!(job.last_error, None);
        assert!(!job.is_ready(T0), "a live lease is not ready");
    }

    #[test]
    fn an_expired_lease_is_ready_again_and_records_the_lost_attempt() {
        let mut job = running(2, "w1");
        let later = T0 + MINUTE;
        assert!(
            job.lease_expired(later),
            "a lease ends at expires_at exactly"
        );
        assert!(job.is_ready(later));
        job.claim(w("w2"), MINUTE, later);
        assert_eq!(job.attempt, 2);
        assert_eq!(job.last_error.as_deref(), Some(LEASE_EXPIRED));
        assert_eq!(job.lease().map(|l| l.worker.as_str()), Some("w2"));
    }

    #[test]
    fn an_expired_lease_on_the_last_attempt_is_dead() {
        let mut job = running(1, "w1");
        let later = T0 + MINUTE;
        assert!(!job.is_ready(later));
        assert!(job.is_expired_for_good(later));
        job.expire(later);
        assert_eq!(job.state, State::Dead);
        assert_eq!(job.last_error.as_deref(), Some(LEASE_EXPIRED));
        assert_eq!(job.updated_at, later);
    }

    #[test]
    fn heartbeat_extends_the_lease_from_now() {
        let mut job = running(5, "w1");
        let now = T0 + Duration::from_secs(10);
        job.heartbeat(&w("w1"), Duration::from_secs(5), now)
            .unwrap();
        assert_eq!(
            job.lease().map(|l| l.expires_at),
            Some(now + Duration::from_secs(5))
        );
        assert_eq!(job.updated_at, now);
    }

    #[test]
    fn only_the_holder_of_a_live_lease_may_act() {
        let job = running(5, "w1");
        let cases = [
            ("another worker", w("w2"), T0),
            ("the holder after expiry", w("w1"), T0 + MINUTE),
        ];
        for (name, worker, now) in cases {
            let mut j = job.clone();
            let lost = |r: Result<(), Error>| matches!(r, Err(Error::LeaseLost { .. }));
            assert!(lost(j.heartbeat(&worker, MINUTE, now)), "{name}: heartbeat");
            assert!(
                lost(j.complete(&worker, Value::Null, now)),
                "{name}: complete"
            );
            assert!(
                lost(j.fail(&worker, Failure::Retryable("x".into()), BASE, now)),
                "{name}: fail"
            );
            assert_eq!(j, job, "{name}: a refused transition changes nothing");
        }
        let mut q = queued(5);
        assert!(matches!(
            q.complete(&w("w1"), Value::Null, T0),
            Err(Error::LeaseLost { .. })
        ));
    }

    #[test]
    fn complete_stores_the_result_and_ends_the_lease() {
        let mut job = running(5, "w1");
        job.complete(&w("w1"), json!({"sent": true}), T0).unwrap();
        assert_eq!(
            job.state,
            State::Succeeded {
                result: json!({"sent": true})
            }
        );
        assert_eq!(job.lease(), None);
        assert!(
            job.complete(&w("w1"), Value::Null, T0).is_err(),
            "completing twice"
        );
    }

    #[test]
    fn fail_retries_after_a_backoff_while_attempts_are_left() {
        let mut job = running(3, "w1");
        job.fail(
            &w("w1"),
            Failure::Retryable("smtp timeout".into()),
            BASE,
            T0,
        )
        .unwrap();
        assert_eq!(job.state, State::Queued);
        assert_eq!(job.last_error.as_deref(), Some("smtp timeout"));
        assert_eq!(job.run_at, T0 + BASE, "the first failure waits one base");

        let second = job.run_at;
        job.claim(w("w1"), MINUTE, second);
        job.fail(&w("w1"), Failure::Retryable("again".into()), BASE, second)
            .unwrap();
        assert_eq!(job.run_at, second + BASE * 2);

        let third = job.run_at;
        job.claim(w("w1"), MINUTE, third);
        job.fail(&w("w1"), Failure::Retryable("last".into()), BASE, third)
            .unwrap();
        assert_eq!(job.state, State::Dead, "out of attempts");
        assert_eq!(job.run_at, third, "a dead job's run_at is unchanged");
        assert_eq!(job.last_error.as_deref(), Some("last"));
    }

    #[test]
    fn a_permanent_failure_is_dead_at_once() {
        let mut job = running(5, "w1");
        job.fail(&w("w1"), Failure::Permanent("bad address".into()), BASE, T0)
            .unwrap();
        assert_eq!(job.state, State::Dead);
        assert_eq!(job.run_at, T0);
        assert_eq!(job.last_error.as_deref(), Some("bad address"));
    }

    #[test]
    fn last_error_survives_success() {
        let mut job = running(5, "w1");
        job.fail(&w("w1"), Failure::Retryable("transient".into()), BASE, T0)
            .unwrap();
        let t = job.run_at;
        job.claim(w("w1"), MINUTE, t);
        job.complete(&w("w1"), Value::Null, t).unwrap();
        assert_eq!(job.last_error.as_deref(), Some("transient"));
    }

    #[test]
    fn only_a_queued_job_can_be_cancelled() {
        let mut job = queued(5);
        job.cancel(T0 + MINUTE).unwrap();
        assert_eq!(job.state, State::Cancelled);
        assert_eq!(job.updated_at, T0 + MINUTE);
        assert!(matches!(
            job.cancel(T0),
            Err(Error::NotCancellable {
                state: StateName::Cancelled,
                ..
            })
        ));
        let mut job = running(5, "w1");
        assert!(matches!(
            job.cancel(T0),
            Err(Error::NotCancellable {
                state: StateName::Running,
                ..
            })
        ));
    }

    #[test]
    fn claim_order_is_priority_then_run_at_then_creation_then_id() {
        let at = |priority: i64, run_at: OffsetDateTime, created_at: OffsetDateTime| {
            let mut job = queued(5);
            job.priority = Priority::try_from(priority).unwrap();
            job.run_at = run_at;
            job.created_at = created_at;
            job
        };
        let high = at(5, T0 + MINUTE * 3, T0);
        let early = at(0, T0, T0);
        let early_later = at(0, T0, T0 + MINUTE);
        let late = at(0, T0 + MINUTE, T0);
        let low = at(-1, T0, T0);
        let mut jobs = vec![
            low.clone(),
            late.clone(),
            early_later.clone(),
            high.clone(),
            early.clone(),
        ];
        jobs.sort_by(Job::claim_order);
        assert_eq!(jobs, vec![high, early, early_later, late, low]);
    }

    #[test]
    fn states_have_names() {
        for state in StateName::ALL {
            assert_eq!(state.as_str().parse::<StateName>().unwrap(), state);
        }
        assert!("paused".parse::<StateName>().is_err());
        assert!(StateName::Dead.is_terminal() && !StateName::Running.is_terminal());
    }

    #[test]
    fn stats_count_by_state() {
        let mut stats = Stats::default();
        stats.add(StateName::Queued, 2);
        stats.add(StateName::Dead, 1);
        stats.add(StateName::Queued, 1);
        assert_eq!(
            serde_json::to_value(stats).unwrap(),
            json!({"queued": 3, "running": 0, "succeeded": 0, "dead": 1, "cancelled": 0})
        );
    }

    #[test]
    fn times_are_cut_to_microseconds() {
        let t = datetime!(2026-03-01 12:00:00.123_456_789 UTC);
        assert_eq!(to_micros(t), datetime!(2026-03-01 12:00:00.123_456 UTC));
    }
}
