//! The part of the jobq API a worker uses, as a trait, and its HTTP client.

use std::future::Future;
use std::time::Duration;

use reqwest::Url;
use serde::Deserialize;
use serde_json::Value;

use crate::BoxError;
use crate::job::{Failure, JobId};
use crate::rules::{QueueName, WorkerId};

/// What the worker needs from a jobq server, on behalf of one worker on one
/// queue. [`HttpApi`] calls a real server; tests use a fake.
pub trait Api: Send + Sync + 'static {
    /// Claims up to `limit` jobs for `lease`.
    fn claim(
        &self,
        limit: usize,
        lease: Duration,
    ) -> impl Future<Output = Result<Vec<ClaimedJob>, CallError>> + Send;

    /// Extends the lease on job `id` to `lease` from now.
    fn heartbeat(
        &self,
        id: JobId,
        lease: Duration,
    ) -> impl Future<Output = Result<(), CallError>> + Send;

    /// Reports that job `id` succeeded.
    fn complete(
        &self,
        id: JobId,
        result: Value,
    ) -> impl Future<Output = Result<(), CallError>> + Send;

    /// Reports that the attempt at job `id` failed.
    fn fail(
        &self,
        id: JobId,
        failure: Failure,
    ) -> impl Future<Output = Result<(), CallError>> + Send;
}

/// The part of a claimed job the worker uses.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ClaimedJob {
    /// The job's id.
    pub id: JobId,
    /// Which attempt this is, from 1.
    pub attempt: u32,
    /// What to do: `payload.kind` names the handler.
    pub payload: Value,
}

/// A call to the server that did not succeed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CallError {
    /// The server answered with an error.
    #[error("the server answered {status} {code}: {message}")]
    Refused {
        /// The response's status.
        status: u16,
        /// The error's code, such as `lease_lost`; empty if the body did not
        /// have one.
        code: String,
        /// The error's message.
        message: String,
    },
    /// The call did not get an answer: the server is unreachable, slow, or
    /// answered with something that is not the API.
    #[error("calling the server failed")]
    Transport(#[source] BoxError),
}

impl CallError {
    /// Whether the server says this worker no longer holds the job's lease.
    #[must_use]
    pub fn is_lease_lost(&self) -> bool {
        todo!("milestone 4: the server refused with code lease_lost")
    }
}

/// An [`Api`] that calls a jobq server over HTTP with `reqwest`.
#[derive(Debug, Clone)]
pub struct HttpApi {}

impl HttpApi {
    /// A client of the server at `url` for `worker` on `queue`.
    pub fn new(url: &Url, queue: QueueName, worker: WorkerId) -> Result<Self, CallError> {
        todo!("milestone 4: a reqwest::Client whose every request has a timeout")
    }
}

impl Api for HttpApi {
    async fn claim(&self, limit: usize, lease: Duration) -> Result<Vec<ClaimedJob>, CallError> {
        todo!("milestone 4: POST /v1/queues/{{queue}}/claim, and the jobs from the answer")
    }

    async fn heartbeat(&self, id: JobId, lease: Duration) -> Result<(), CallError> {
        todo!("milestone 4: POST /v1/jobs/{{id}}/heartbeat")
    }

    async fn complete(&self, id: JobId, result: Value) -> Result<(), CallError> {
        todo!("milestone 4: POST /v1/jobs/{{id}}/complete")
    }

    async fn fail(&self, id: JobId, failure: Failure) -> Result<(), CallError> {
        todo!("milestone 4: POST /v1/jobs/{{id}}/fail, with retry false for a permanent failure")
    }
}
