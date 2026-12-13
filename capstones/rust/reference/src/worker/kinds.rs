//! The built-in job kinds (SPEC.md, "Job kinds"), which exist so that the
//! conformance suite can observe the worker.
//!
//! A handler is an `async fn` that returns the job's result or how it failed.
//! It must tolerate being dropped at any `.await` (the worker drops it when
//! the lease is lost or a shutdown runs out of time), and since its job may
//! run again elsewhere, it must be idempotent: SPEC.md, "Non-goals".

use std::num::NonZeroU32;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use time::OffsetDateTime;

use super::ClaimedJob;
use crate::job::Failure;

/// Runs a job by the kind its payload names.
pub(super) async fn run(job: &ClaimedJob) -> Result<Value, Failure> {
    match job.payload.get("kind") {
        Some(Value::String(kind)) => match kind.as_str() {
            "echo" => Ok(echo(read(kind, &job.payload)?)),
            "sleep" => sleep(read(kind, &job.payload)?).await,
            "fail" => fail(read(kind, &job.payload)?),
            "flaky" => flaky(read(kind, &job.payload)?, job.attempt),
            _ => Err(Failure::Permanent(format!("unknown kind {kind:?}"))),
        },
        Some(other) => Err(Failure::Permanent(format!(
            "unknown kind {other}: payload.kind must be a string"
        ))),
        None => Err(Failure::Permanent(
            "unknown kind: the payload has no kind".to_owned(),
        )),
    }
}

/// Reads a kind's payload. A payload the kind cannot use will not improve on
/// a retry, so the failure is permanent.
fn read<T: DeserializeOwned>(kind: &str, payload: &Value) -> Result<T, Failure> {
    serde_path_to_error::deserialize(payload)
        .map_err(|e| Failure::Permanent(format!("{kind}: payload.{}: {}", e.path(), e.inner())))
}

#[derive(Deserialize)]
struct Echo {
    #[serde(default)]
    value: Value,
}

fn echo(p: Echo) -> Value {
    p.value
}

#[derive(Deserialize)]
struct Sleep {
    ms: u64,
}

#[derive(Serialize)]
struct Slept {
    #[serde(with = "time::serde::rfc3339")]
    started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    finished_at: OffsetDateTime,
}

/// Sleeps, honouring cancellation: dropping the future cancels the timer.
async fn sleep(p: Sleep) -> Result<Value, Failure> {
    let started_at = OffsetDateTime::now_utc();
    tokio::time::sleep(std::time::Duration::from_millis(p.ms)).await;
    let slept = Slept {
        started_at,
        finished_at: OffsetDateTime::now_utc(),
    };
    serde_json::to_value(slept)
        .map_err(|e| Failure::Retryable(format!("sleep: recording the times: {e}")))
}

#[derive(Deserialize)]
struct Fail {
    error: String,
}

fn fail(p: Fail) -> Result<Value, Failure> {
    Err(Failure::Retryable(p.error))
}

#[derive(Clone, Copy, Deserialize)]
struct Flaky {
    succeed_on: NonZeroU32,
}

fn flaky(p: Flaky, attempt: u32) -> Result<Value, Failure> {
    if attempt < p.succeed_on.get() {
        return Err(Failure::Retryable(format!(
            "flaky: attempt {attempt} of the {} it takes",
            p.succeed_on
        )));
    }
    let mut result = Map::new();
    result.insert("attempt".to_owned(), attempt.into());
    Ok(Value::Object(result))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::job::JobId;

    async fn run_payload(payload: Value, attempt: u32) -> Result<Value, Failure> {
        run(&ClaimedJob {
            id: JobId::new(),
            attempt,
            payload,
        })
        .await
    }

    fn permanent(r: &Result<Value, Failure>) -> bool {
        matches!(r, Err(Failure::Permanent(_)))
    }

    #[tokio::test]
    async fn echo_returns_its_value() {
        let r = run_payload(json!({"kind": "echo", "value": {"a": [1, "two", null]}}), 1).await;
        assert_eq!(r, Ok(json!({"a": [1, "two", null]})));
        assert_eq!(
            run_payload(json!({"kind": "echo"}), 1).await,
            Ok(Value::Null)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn sleep_sleeps_for_ms() {
        let start = tokio::time::Instant::now();
        let r = run_payload(json!({"kind": "sleep", "ms": 300}), 1)
            .await
            .unwrap();
        assert_eq!(start.elapsed(), std::time::Duration::from_millis(300));
        assert!(
            r["started_at"].is_string() && r["finished_at"].is_string(),
            "{r}"
        );
    }

    #[tokio::test]
    async fn fail_fails_with_its_error_and_may_be_retried() {
        let r = run_payload(json!({"kind": "fail", "error": "printer on fire"}), 1).await;
        assert_eq!(r, Err(Failure::Retryable("printer on fire".into())));
    }

    #[tokio::test]
    async fn flaky_fails_until_its_attempt() {
        let p = json!({"kind": "flaky", "succeed_on": 3});
        assert!(matches!(
            run_payload(p.clone(), 2).await,
            Err(Failure::Retryable(_))
        ));
        assert_eq!(run_payload(p, 3).await, Ok(json!({"attempt": 3})));
    }

    #[tokio::test]
    async fn unknown_kinds_fail_for_good_and_say_which() {
        let r = run_payload(json!({"kind": "resize-image"}), 1).await;
        assert_eq!(
            r,
            Err(Failure::Permanent(r#"unknown kind "resize-image""#.into()))
        );
        assert!(permanent(&run_payload(json!({"no": "kind"}), 1).await));
        assert!(permanent(&run_payload(json!({"kind": 7}), 1).await));
    }

    #[tokio::test]
    async fn unusable_payloads_fail_for_good() {
        for payload in [
            json!({"kind": "sleep", "ms": -5}),
            json!({"kind": "sleep", "ms": "soon"}),
            json!({"kind": "sleep"}),
            json!({"kind": "flaky", "succeed_on": "x"}),
            json!({"kind": "flaky", "succeed_on": 0}),
            json!({"kind": "fail", "error": 42}),
        ] {
            let r = run_payload(payload.clone(), 1).await;
            assert!(permanent(&r), "{payload}: {r:?}");
        }
        let r = run_payload(json!({"kind": "sleep", "ms": -5}), 1).await;
        assert!(r.unwrap_err().message().starts_with("sleep: payload.ms: "));
    }
}
