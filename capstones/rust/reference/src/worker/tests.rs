//! The worker against a fake server, on Tokio's paused clock: time moves
//! only when every task is waiting on a timer, so these tests take
//! milliseconds and their timings are exact.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{Api, CallError, ClaimedJob, Config, Worker};
use crate::job::{Failure, JobId};

#[derive(Debug, Clone, PartialEq)]
enum Call {
    Claim(usize),
    Heartbeat(JobId),
    Complete(JobId, Value),
    Fail(JobId, Failure),
}

/// A server that hands out the jobs it is given, refuses heartbeats on the
/// jobs marked lost, and records every call with the time it came.
#[derive(Clone)]
struct Fake(Arc<State>);

struct State {
    start: Instant,
    ready: Mutex<VecDeque<ClaimedJob>>,
    lost: Mutex<HashSet<JobId>>,
    claims_fail: Mutex<bool>,
    calls: Mutex<Vec<(Duration, Call)>>,
}

impl Fake {
    fn new() -> Self {
        Fake(Arc::new(State {
            start: Instant::now(),
            ready: Mutex::default(),
            lost: Mutex::default(),
            claims_fail: Mutex::new(false),
            calls: Mutex::default(),
        }))
    }

    fn add(&self, payload: Value) -> JobId {
        let id = JobId::new();
        self.0.ready.lock().unwrap().push_back(ClaimedJob {
            id,
            attempt: 1,
            payload,
        });
        id
    }

    fn record(&self, call: Call) {
        self.0
            .calls
            .lock()
            .unwrap()
            .push((self.0.start.elapsed(), call));
    }

    fn calls(&self) -> Vec<(Duration, Call)> {
        self.0.calls.lock().unwrap().clone()
    }

    fn reports(&self) -> Vec<(Duration, Call)> {
        let reported = |c: &Call| matches!(c, Call::Complete(..) | Call::Fail(..));
        self.calls()
            .into_iter()
            .filter(|(_, c)| reported(c))
            .collect()
    }

    /// Waits until `n` jobs have been reported, letting the clock run.
    async fn wait_for_reports(&self, n: usize) {
        while self.reports().len() < n {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
}

#[allow(clippy::unused_async_trait_impl)] // a fake answers at once
impl Api for Fake {
    async fn claim(&self, limit: usize, _lease: Duration) -> Result<Vec<ClaimedJob>, CallError> {
        self.record(Call::Claim(limit));
        if *self.0.claims_fail.lock().unwrap() {
            return Err(CallError::Transport("connection refused".into()));
        }
        let mut ready = self.0.ready.lock().unwrap();
        let n = limit.min(ready.len());
        Ok(ready.drain(..n).collect())
    }

    async fn heartbeat(&self, id: JobId, _lease: Duration) -> Result<(), CallError> {
        self.record(Call::Heartbeat(id));
        if self.0.lost.lock().unwrap().contains(&id) {
            return Err(CallError::Refused {
                status: 409,
                code: "lease_lost".into(),
                message: "lost".into(),
            });
        }
        Ok(())
    }

    async fn complete(&self, id: JobId, result: Value) -> Result<(), CallError> {
        self.record(Call::Complete(id, result));
        Ok(())
    }

    async fn fail(&self, id: JobId, failure: Failure) -> Result<(), CallError> {
        self.record(Call::Fail(id, failure));
        Ok(())
    }
}

fn config(concurrency: usize) -> Config {
    Config {
        queue: "q".parse().unwrap(),
        id: "w1".parse().unwrap(),
        concurrency,
        lease: Duration::from_secs(3),
        poll: Duration::from_millis(200),
        shutdown_timeout: Duration::from_secs(10),
    }
}

/// Starts a worker; returns its shutdown token and its task.
fn start(fake: &Fake, config: Config) -> (CancellationToken, tokio::task::JoinHandle<()>) {
    let shutdown = CancellationToken::new();
    let task = tokio::spawn(Worker::new(fake.clone(), config).run(shutdown.clone()));
    (shutdown, task)
}

const fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

const fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

#[tokio::test(start_paused = true)]
async fn runs_jobs_and_reports_their_outcomes() {
    let fake = Fake::new();
    let echo = fake.add(json!({"kind": "echo", "value": [1, 2]}));
    let fail = fake.add(json!({"kind": "fail", "error": "printer on fire"}));
    let unknown = fake.add(json!({"kind": "resize"}));
    let (shutdown, task) = start(&fake, config(4));
    fake.wait_for_reports(3).await;
    shutdown.cancel();
    task.await.unwrap();

    let reports: Vec<_> = fake.reports().into_iter().map(|(_, c)| c).collect();
    assert!(
        reports.contains(&Call::Complete(echo, json!([1, 2]))),
        "{reports:?}"
    );
    assert!(reports.contains(&Call::Fail(
        fail,
        Failure::Retryable("printer on fire".into())
    )));
    assert!(reports.contains(&Call::Fail(
        unknown,
        Failure::Permanent(r#"unknown kind "resize""#.into())
    )));
}

#[tokio::test(start_paused = true)]
async fn heartbeats_every_third_of_the_lease() {
    let fake = Fake::new();
    let id = fake.add(json!({"kind": "sleep", "ms": 10_500}));
    let (shutdown, task) = start(&fake, config(1));
    fake.wait_for_reports(1).await;
    shutdown.cancel();
    task.await.unwrap();

    let beats: Vec<_> = fake
        .calls()
        .into_iter()
        .filter(|(_, c)| *c == Call::Heartbeat(id))
        .map(|(at, _)| at)
        .collect();
    assert_eq!(
        beats,
        (1..=10).map(secs).collect::<Vec<_>>(),
        "a 3 s lease is renewed every second"
    );
    assert_eq!(fake.reports()[0].0, ms(10_500));
}

#[tokio::test(start_paused = true)]
async fn holds_at_most_concurrency_jobs_and_claims_only_free_slots() {
    let fake = Fake::new();
    for _ in 0..5 {
        fake.add(json!({"kind": "sleep", "ms": 1000}));
    }
    let (shutdown, task) = start(&fake, config(2));
    fake.wait_for_reports(5).await;
    shutdown.cancel();
    task.await.unwrap();

    // Replay the calls: a claim takes jobs, a report gives one back.
    let (mut held, mut peak) = (0usize, 0usize);
    let mut ready = 5usize;
    for (_, call) in fake.calls() {
        match call {
            Call::Claim(limit) => {
                assert!(
                    held + limit <= 2,
                    "asked for {limit} jobs while holding {held}"
                );
                let got = limit.min(ready);
                ready -= got;
                held += got;
            }
            Call::Complete(..) | Call::Fail(..) => held -= 1,
            Call::Heartbeat(_) => {}
        }
        peak = peak.max(held);
    }
    assert_eq!(peak, 2, "two jobs ran at once");
    let finished: Vec<_> = fake.reports().into_iter().map(|(at, _)| at).collect();
    assert_eq!(finished, [secs(1), secs(1), secs(2), secs(2), secs(3)]);
}

#[tokio::test(start_paused = true)]
async fn waits_a_poll_interval_after_a_claim_that_found_less_than_it_asked() {
    let fake = Fake::new();
    let (shutdown, task) = start(&fake, config(4));
    tokio::time::sleep(ms(1100)).await;
    shutdown.cancel();
    task.await.unwrap();

    let claims: Vec<_> = fake.calls().into_iter().map(|(at, _)| at).collect();
    assert_eq!(claims, (0..=5).map(|n| ms(200 * n)).collect::<Vec<_>>());
}

#[tokio::test(start_paused = true)]
async fn survives_a_failing_server() {
    let fake = Fake::new();
    *fake.0.claims_fail.lock().unwrap() = true;
    let (shutdown, task) = start(&fake, config(4));
    tokio::time::sleep(ms(500)).await;
    *fake.0.claims_fail.lock().unwrap() = false;
    let id = fake.add(json!({"kind": "echo", "value": 1}));
    fake.wait_for_reports(1).await;
    shutdown.cancel();
    task.await.unwrap();
    assert_eq!(fake.reports()[0].1, Call::Complete(id, json!(1)));
}

#[tokio::test(start_paused = true)]
async fn a_lost_lease_cancels_the_job_and_frees_its_slot() {
    let fake = Fake::new();
    let doomed = fake.add(json!({"kind": "sleep", "ms": 60_000}));
    fake.0.lost.lock().unwrap().insert(doomed);
    let (shutdown, task) = start(&fake, config(1));
    tokio::time::sleep(ms(1500)).await; // past the first heartbeat, at 1 s
    let next = fake.add(json!({"kind": "echo"}));
    fake.wait_for_reports(1).await;
    shutdown.cancel();
    task.await.unwrap();

    let reports: Vec<_> = fake.reports().into_iter().map(|(_, c)| c).collect();
    assert_eq!(
        reports,
        [Call::Complete(next, Value::Null)],
        "nothing is reported for the lost job"
    );
    let beats = fake
        .calls()
        .iter()
        .filter(|(_, c)| *c == Call::Heartbeat(doomed))
        .count();
    assert_eq!(beats, 1, "the job stops at the refused heartbeat");
}

#[tokio::test(start_paused = true)]
async fn shutdown_drains_running_jobs_and_claims_no_more() {
    let fake = Fake::new();
    let id = fake.add(json!({"kind": "sleep", "ms": 1500}));
    let (shutdown, task) = start(&fake, config(2));
    tokio::time::sleep(ms(100)).await;
    fake.add(json!({"kind": "echo"}));
    shutdown.cancel();
    task.await.unwrap();

    let calls = fake.calls();
    let last_claim = calls
        .iter()
        .filter(|(_, c)| matches!(c, Call::Claim(_)))
        .map(|(at, _)| *at)
        .max();
    assert_eq!(
        last_claim,
        Some(Duration::ZERO),
        "no claim after the shutdown began"
    );
    assert_eq!(
        fake.reports(),
        [(ms(1500), Call::Complete(id, fake_sleep_result(&calls)))]
    );
}

/// The result the sleep job reported, which holds wall-clock times.
fn fake_sleep_result(calls: &[(Duration, Call)]) -> Value {
    calls
        .iter()
        .find_map(|(_, c)| match c {
            Call::Complete(_, result) => Some(result.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[tokio::test(start_paused = true)]
async fn a_shutdown_that_runs_out_of_time_abandons_jobs_unreported() {
    let fake = Fake::new();
    fake.add(json!({"kind": "sleep", "ms": 20_000}));
    let config = Config {
        shutdown_timeout: ms(300),
        ..config(1)
    };
    let (shutdown, task) = start(&fake, config);
    tokio::time::sleep(ms(100)).await;
    let began = Instant::now();
    shutdown.cancel();
    task.await.unwrap();

    assert_eq!(
        began.elapsed(),
        ms(300),
        "the worker stops at the shutdown timeout"
    );
    assert_eq!(fake.reports(), [], "an abandoned job is left to its lease");
}
