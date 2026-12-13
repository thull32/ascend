//! Where submissions are graded: in this process, or in the separate grading
//! service (`ascend-api --serve-grader`, reached over the private network).
//!
//! The service exists for two reasons. Isolation: the service holds the
//! WebAssembly runtimes and nothing else (no database URL, no API keys), so
//! even a sandbox escape would land somewhere with nothing to take. And
//! scale: grading is CPU-bound and bursty, so it gets its own replicas and
//! can grow without growing the API (or its database connections).
use std::time::Duration;

use ascend_grader::{GradeError, Grader, Job, Outcome, ProgramJob, ProgramOutcome};
use secrecy::{ExposeSecret, SecretString};
use serde::de::DeserializeOwned;

#[derive(Clone)]
pub enum GradingBackend {
    Local(Grader),
    Remote(RemoteGrader),
}

impl GradingBackend {
    pub async fn run(&self, job: Job) -> Result<Outcome, GradeError> {
        match self {
            GradingBackend::Local(g) => g.run(job).await,
            GradingBackend::Remote(r) => r.run(job).await,
        }
    }

    /// Runs a compiled test binary's tests (Rust, Go).
    pub async fn run_program(&self, job: ProgramJob) -> Result<ProgramOutcome, GradeError> {
        match self {
            GradingBackend::Local(g) => g.run_program(job).await,
            GradingBackend::Remote(r) => r.run_program(job).await,
        }
    }

    /// The in-process grader, if grading happens here.
    pub fn local(&self) -> Option<&Grader> {
        match self {
            GradingBackend::Local(g) => Some(g),
            GradingBackend::Remote(_) => None,
        }
    }
}

/// Headers carrying the caller's trace context to the service (W3C
/// `traceparent`), so a grading run shows up inside the request's trace.
/// Supplied by the binary, which owns the tracing setup.
pub type TraceHeaders = fn() -> Vec<(String, String)>;

#[derive(Clone)]
pub struct RemoteGrader {
    client: reqwest::Client,
    /// The service's base URL, without a trailing slash.
    url: String,
    token: SecretString,
    trace_headers: TraceHeaders,
}

/// Time for the service's queue and the network, on top of a job's budget.
const QUEUE_AND_NETWORK: Duration = Duration::from_secs(60);
/// Compiling a test binary, on top of its tests' budget: about 0.5 s for a
/// 9 MB Go binary on one core, so this covers the 32 MiB cap on a slow one.
const PROGRAM_COMPILE: Duration = Duration::from_secs(10);

impl RemoteGrader {
    pub fn new(url: &str, token: SecretString) -> anyhow::Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            // A new connection per request: the service's internal DNS name
            // resolves to its replicas, so each request (and each retry) can
            // land on a different one instead of pinning to a pooled socket.
            .pool_max_idle_per_host(0)
            .user_agent(concat!("ascend/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self { client, url: url.trim_end_matches('/').to_string(), token, trace_headers: Vec::new })
    }

    pub fn with_trace_headers(mut self, trace_headers: TraceHeaders) -> Self {
        self.trace_headers = trace_headers;
        self
    }

    /// Grades a function-style job (`POST /grade`).
    pub async fn run(&self, job: Job) -> Result<Outcome, GradeError> {
        let cases = u32::try_from(job.cases.len().max(1)).unwrap_or(u32::MAX);
        // The service's own budget plus room for its queue and the network.
        let timeout = job.time_limit.saturating_mul(cases) + QUEUE_AND_NETWORK;
        self.send("grade", &job, timeout).await
    }

    /// Runs a compiled test binary's tests (`POST /run`). The module travels
    /// as base64, so a request is up to about 43 MB.
    pub async fn run_program(&self, job: ProgramJob) -> Result<ProgramOutcome, GradeError> {
        let timeout = job.budget() + PROGRAM_COMPILE + QUEUE_AND_NETWORK;
        self.send("run", &job, timeout).await
    }

    /// Sends a job; on a busy or failed replica, tries once more (grading
    /// has no side effects, so a retry is always safe). A timeout is not
    /// retried: the job itself is slow, and a second run would double the
    /// learner's wait.
    async fn send<J: serde::Serialize, O: DeserializeOwned>(
        &self,
        path: &str,
        job: &J,
        timeout: Duration,
    ) -> Result<O, GradeError> {
        let url = format!("{}/{path}", self.url);
        // Serialised once: a program job carries a module of megabytes.
        let body = serde_json::to_vec(job).map_err(|e| GradeError::Internal(format!("grading request: {e}")))?;
        let mut last = GradeError::Busy;
        for attempt in 0..2 {
            let mut request = self
                .client
                .post(&url)
                .bearer_auth(self.token.expose_secret())
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .timeout(timeout);
            for (name, value) in (self.trace_headers)() {
                request = request.header(name, value);
            }
            let sent = request.body(body.clone()).send().await;
            match sent {
                Ok(r) if r.status().is_success() => {
                    return r.json::<O>().await.map_err(|e| GradeError::Internal(format!("grading reply: {e}")));
                }
                Ok(r) if r.status() == reqwest::StatusCode::SERVICE_UNAVAILABLE => last = GradeError::Busy,
                Ok(r) => return Err(GradeError::Internal(format!("grading service returned {}", r.status()))),
                Err(e) if e.is_timeout() => return Err(GradeError::Internal(format!("grading service: {e}"))),
                // Unreachable, or the replica went away mid-request (a
                // deploy, a crash): another replica may take it.
                Err(e) => last = GradeError::Internal(format!("grading service: {e}")),
            }
            if attempt == 0 {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        Err(last)
    }
}
