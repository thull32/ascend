//! One handler per endpoint, and the JSON shapes they read and write.
//!
//! Each handler decodes its body first, then reads its path, so that the
//! errors come in the spec's order (400 before 404); the extractors in
//! `extract.rs` take care of 415 and 413 before that.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::header::{CONTENT_TYPE, LOCATION};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use time::{OffsetDateTime, UtcOffset};
use tracing::info;

use super::App;
use super::error::ApiError;
use super::extract::{JobPath, JsonBody};
use crate::Error;
use crate::job::{Failure, Idempotency, Job, JobId, NewJob, Payload, StateName, to_micros};
use crate::rules::{
    ClaimLimit, IdempotencyKey, LeaseSeconds, MaxAttempts, Priority, QueueName, WorkerId,
};
use crate::store::{Enqueued, Store};

type AppState<S> = State<Arc<App<S>>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EnqueueRequest {
    payload: Payload,
    #[serde(default, with = "time::serde::rfc3339::option")]
    run_at: Option<OffsetDateTime>,
    max_attempts: Option<MaxAttempts>,
    priority: Option<Priority>,
}

pub(super) async fn enqueue<S: Store>(
    State(app): AppState<S>,
    Path(queue): Path<String>,
    headers: HeaderMap,
    body: JsonBody<EnqueueRequest>,
) -> Result<Response, ApiError> {
    let JsonBody { value: req, bytes } = body;
    let queue = queue_name(queue)?;
    let key = headers
        .get("idempotency-key")
        .map_or(&b""[..], |v| v.as_bytes());
    let key = IdempotencyKey::from_header(key).map_err(|v| Error::invalid("Idempotency-Key", v))?;
    // In UTC, and cut to microseconds: Postgres keeps no more, and cutting
    // here makes every store return the time the client will see later.
    // (`to_offset` would panic for a time that leaves the year range in UTC.)
    let run_at = match req.run_at {
        Some(t) => Some(to_micros(t.checked_to_offset(UtcOffset::UTC).ok_or_else(
            || Error::invalid("run_at", "is out of range once converted to UTC"),
        )?)),
        None => None,
    };
    let new = NewJob {
        queue,
        payload: req.payload,
        run_at,
        max_attempts: req.max_attempts.unwrap_or_default(),
        priority: req.priority.unwrap_or_default(),
        idempotency: key.map(|key| Idempotency {
            key,
            fingerprint: Sha256::digest(&bytes).into(),
        }),
    };
    Ok(match app.store.enqueue(new).await? {
        Enqueued::Created(job) => {
            app.metrics.enqueued(&job.queue);
            let location = format!("/v1/jobs/{}", job.id);
            (StatusCode::CREATED, [(LOCATION, location)], job_json(&job)).into_response()
        }
        Enqueued::Existing(job) => job_json(&job).into_response(),
    })
}

pub(super) async fn get_job<S: Store>(
    State(app): AppState<S>,
    id: JobPath,
) -> Result<Response, ApiError> {
    let job = app.store.get(id.id()?).await?;
    Ok(job_json(&job).into_response())
}

pub(super) async fn cancel<S: Store>(
    State(app): AppState<S>,
    id: JobPath,
) -> Result<Response, ApiError> {
    let job = app.store.cancel(id.id()?).await?;
    app.metrics.finished(&job);
    Ok(job_json(&job).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ClaimRequest {
    worker: WorkerId,
    limit: ClaimLimit,
    lease_seconds: LeaseSeconds,
}

pub(super) async fn claim<S: Store>(
    State(app): AppState<S>,
    Path(queue): Path<String>,
    body: JsonBody<ClaimRequest>,
) -> Result<Response, ApiError> {
    let req = body.value;
    let queue = queue_name(queue)?;
    let claimed = app
        .store
        .claim(&queue, &req.worker, req.limit, req.lease_seconds.duration())
        .await?;
    for job in &claimed.expired {
        info!(job_id = %job.id, queue = %job.queue, attempt = job.attempt, "job dead: its lease expired on the last attempt");
        app.metrics.finished(job);
    }
    let jobs = claimed.jobs.iter().map(JobJson::from).collect();
    Ok(Json(ClaimResponse { jobs }).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HeartbeatRequest {
    worker: WorkerId,
    lease_seconds: LeaseSeconds,
}

pub(super) async fn heartbeat<S: Store>(
    State(app): AppState<S>,
    id: JobPath,
    body: JsonBody<HeartbeatRequest>,
) -> Result<Response, ApiError> {
    let req = body.value;
    let job = app
        .store
        .heartbeat(id.id()?, &req.worker, req.lease_seconds.duration())
        .await?;
    Ok(job_json(&job).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CompleteRequest {
    worker: WorkerId,
    /// Absent and `null` both store `null`.
    #[serde(default)]
    result: Value,
}

pub(super) async fn complete<S: Store>(
    State(app): AppState<S>,
    id: JobPath,
    body: JsonBody<CompleteRequest>,
) -> Result<Response, ApiError> {
    let req = body.value;
    let job = app
        .store
        .complete(id.id()?, &req.worker, req.result)
        .await?;
    app.metrics.finished(&job);
    Ok(job_json(&job).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FailRequest {
    worker: WorkerId,
    error: String,
    retry: Option<bool>,
}

pub(super) async fn fail<S: Store>(
    State(app): AppState<S>,
    id: JobPath,
    body: JsonBody<FailRequest>,
) -> Result<Response, ApiError> {
    let req = body.value;
    if req.error.is_empty() {
        return Err(Error::invalid("error", "must not be empty").into());
    }
    let failure = if req.retry.unwrap_or(true) {
        Failure::Retryable(req.error)
    } else {
        Failure::Permanent(req.error)
    };
    let job = app.store.fail(id.id()?, &req.worker, failure).await?;
    app.metrics.finished(&job);
    Ok(job_json(&job).into_response())
}

pub(super) async fn stats<S: Store>(
    State(app): AppState<S>,
    Path(queue): Path<String>,
) -> Result<Json<crate::job::Stats>, ApiError> {
    let queue = queue_name(queue)?;
    Ok(Json(app.store.stats(&queue).await?))
}

/// The body of a healthy `/healthz` or `/readyz`.
#[derive(Serialize)]
pub(super) struct Status {
    status: &'static str,
}

const OK: Status = Status { status: "ok" };

pub(super) async fn healthz() -> Json<Status> {
    Json(OK)
}

pub(super) async fn readyz<S: Store>(State(app): AppState<S>) -> Result<Json<Status>, ApiError> {
    if app.shutdown.is_cancelled() {
        return Err(ApiError::ShuttingDown);
    }
    app.store.ping().await.map_err(ApiError::NotReady)?;
    Ok(Json(OK))
}

pub(super) async fn metrics<S: Store>(State(app): AppState<S>) -> Result<Response, ApiError> {
    let (content_type, text) = app.metrics.render()?;
    Ok(([(CONTENT_TYPE, content_type)], text).into_response())
}

fn queue_name(name: String) -> Result<QueueName, Error> {
    QueueName::try_from(name).map_err(|v| Error::invalid("queue", v))
}

fn job_json(job: &Job) -> Json<JobJson<'_>> {
    Json(JobJson::from(job))
}

#[derive(Serialize)]
struct ClaimResponse<'a> {
    /// `[]` rather than `null` when empty: a `Vec` always serializes as an
    /// array.
    jobs: Vec<JobJson<'a>>,
}

/// A job as the API shows it: all 14 members, `null` where they do not
/// apply, times in RFC 3339 UTC.
#[derive(Serialize)]
struct JobJson<'a> {
    id: JobId,
    queue: &'a QueueName,
    state: StateName,
    payload: &'a Payload,
    result: &'a Value,
    last_error: Option<&'a str>,
    attempt: u32,
    max_attempts: MaxAttempts,
    priority: Priority,
    #[serde(with = "time::serde::rfc3339")]
    run_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    lease_expires_at: Option<OffsetDateTime>,
    worker: Option<&'a WorkerId>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

impl<'a> From<&'a Job> for JobJson<'a> {
    fn from(job: &'a Job) -> Self {
        let lease = job.lease();
        JobJson {
            id: job.id,
            queue: &job.queue,
            state: job.state.name(),
            payload: &job.payload,
            result: match &job.state {
                crate::job::State::Succeeded { result } => result,
                _ => &Value::Null,
            },
            last_error: job.last_error.as_deref(),
            attempt: job.attempt,
            max_attempts: job.max_attempts,
            priority: job.priority,
            run_at: job.run_at,
            lease_expires_at: lease.map(|l| l.expires_at),
            worker: lease.map(|l| &l.worker),
            created_at: job.created_at,
            updated_at: job.updated_at,
        }
    }
}
