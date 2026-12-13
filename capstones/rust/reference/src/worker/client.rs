//! The part of the jobq API a worker uses, as a trait, and its HTTP client.

use std::future::Future;
use std::time::Duration;

use reqwest::{Client, Response, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::BoxError;
use crate::job::{Failure, JobId};
use crate::rules::{QueueName, WorkerId};

/// How long any one call to the server may take, connecting included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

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
        matches!(self, CallError::Refused { code, .. } if code == "lease_lost")
    }
}

/// A failed call. Not a `From` impl, which would make reqwest's error type
/// part of this crate's API.
fn transport(e: reqwest::Error) -> CallError {
    CallError::Transport(Box::new(e))
}

/// An [`Api`] that calls a jobq server over HTTP.
#[derive(Debug, Clone)]
pub struct HttpApi {
    http: Client,
    /// The server's URL, without a trailing slash.
    base: String,
    queue: QueueName,
    worker: WorkerId,
}

impl HttpApi {
    /// A client of the server at `url` for `worker` on `queue`.
    pub fn new(url: &Url, queue: QueueName, worker: WorkerId) -> Result<Self, CallError> {
        // Every call has a deadline, so a hung server cannot hold a slot (or
        // a shutdown) forever.
        let http = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(transport)?;
        Ok(HttpApi {
            http,
            base: url.as_str().trim_end_matches('/').to_owned(),
            queue,
            worker,
        })
    }

    async fn post(&self, path: &str, body: &impl Serialize) -> Result<Response, CallError> {
        #[derive(Deserialize)]
        struct Envelope {
            error: Detail,
        }
        #[derive(Deserialize)]
        struct Detail {
            code: String,
            message: String,
        }

        let response = self
            .http
            .post(format!("{}{path}", self.base))
            .json(body)
            .send()
            .await
            .map_err(transport)?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status().as_u16();
        let (code, message) = match response.json::<Envelope>().await {
            Ok(Envelope { error }) => (error.code, error.message),
            Err(_) => (
                String::new(),
                String::from("(a body that is not the API's error format)"),
            ),
        };
        Err(CallError::Refused {
            status,
            code,
            message,
        })
    }
}

/// The lease in whole seconds, as the API takes it. The configuration allows
/// only whole seconds from 1 to 3600.
fn lease_seconds(lease: Duration) -> u64 {
    lease.as_secs().max(1)
}

impl Api for HttpApi {
    async fn claim(&self, limit: usize, lease: Duration) -> Result<Vec<ClaimedJob>, CallError> {
        #[derive(Serialize)]
        struct Request<'a> {
            worker: &'a WorkerId,
            limit: usize,
            lease_seconds: u64,
        }
        #[derive(Deserialize)]
        struct Claimed {
            jobs: Vec<ClaimedJob>,
        }
        let request = Request {
            worker: &self.worker,
            limit,
            lease_seconds: lease_seconds(lease),
        };
        let response = self
            .post(&format!("/v1/queues/{}/claim", self.queue), &request)
            .await?;
        Ok(response.json::<Claimed>().await.map_err(transport)?.jobs)
    }

    async fn heartbeat(&self, id: JobId, lease: Duration) -> Result<(), CallError> {
        #[derive(Serialize)]
        struct Request<'a> {
            worker: &'a WorkerId,
            lease_seconds: u64,
        }
        let request = Request {
            worker: &self.worker,
            lease_seconds: lease_seconds(lease),
        };
        self.post(&format!("/v1/jobs/{id}/heartbeat"), &request)
            .await?;
        Ok(())
    }

    async fn complete(&self, id: JobId, result: Value) -> Result<(), CallError> {
        #[derive(Serialize)]
        struct Request<'a> {
            worker: &'a WorkerId,
            result: Value,
        }
        let request = Request {
            worker: &self.worker,
            result,
        };
        self.post(&format!("/v1/jobs/{id}/complete"), &request)
            .await?;
        Ok(())
    }

    async fn fail(&self, id: JobId, failure: Failure) -> Result<(), CallError> {
        #[derive(Serialize)]
        struct Request<'a> {
            worker: &'a WorkerId,
            error: &'a str,
            retry: bool,
        }
        let request = Request {
            worker: &self.worker,
            error: failure.message(),
            retry: matches!(failure, Failure::Retryable(_)),
        };
        self.post(&format!("/v1/jobs/{id}/fail"), &request).await?;
        Ok(())
    }
}
