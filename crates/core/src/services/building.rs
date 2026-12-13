//! Where Rust and Go submissions are compiled: in this process, or in the
//! builder service (`ascend-builder`, reached over the private network).
//!
//! The service exists for the same reasons as the grading service, more
//! strongly: compilers are large native programs running on untrusted
//! source, so in production they run somewhere that holds no secrets and
//! whose only product is wasm bytes and diagnostics (see `ascend-builder`).
//! Building in this process is for development and for grading reference
//! solutions.
use std::time::Duration;

use ascend_builder::{BuildError, BuildOutput, BuildRequest, Builder};
use secrecy::{ExposeSecret, SecretString};

use super::grading::TraceHeaders;

#[derive(Clone)]
pub enum BuildBackend {
    Local(Builder),
    Remote(RemoteBuilder),
}

impl BuildBackend {
    pub async fn build(&self, req: BuildRequest) -> Result<BuildOutput, BuildError> {
        match self {
            BuildBackend::Local(b) => b.build(req).await,
            BuildBackend::Remote(r) => r.build(req).await,
        }
    }
}

#[derive(Clone)]
pub struct RemoteBuilder {
    client: reqwest::Client,
    /// The service's base URL, without a trailing slash.
    url: String,
    token: SecretString,
    trace_headers: TraceHeaders,
}

/// The service's own limits (`ascend_builder::Options::default`): up to 20 s
/// waiting for a slot, then up to 30 s of toolchain work, after which it
/// answers with a timeout diagnostic. Plus the network and moving a wasm
/// module of up to 32 MiB (about 43 MB as base64) back.
const BUILD_QUEUE_AND_NETWORK: Duration = Duration::from_secs(75);

impl RemoteBuilder {
    pub fn new(url: &str, token: SecretString) -> anyhow::Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            // A new connection per request, so each request (and each retry)
            // can land on a different replica (see `RemoteGrader::new`).
            .pool_max_idle_per_host(0)
            .user_agent(concat!("ascend/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self { client, url: url.trim_end_matches('/').to_string(), token, trace_headers: Vec::new })
    }

    pub fn with_trace_headers(mut self, trace_headers: TraceHeaders) -> Self {
        self.trace_headers = trace_headers;
        self
    }

    /// Builds (`POST /build`). On a busy or unreachable replica, tries once
    /// more: a build has no side effects. A timeout is not retried (the
    /// build itself is slow, and a second one would double the learner's
    /// wait), nor is any other refusal (a bad token is not going to change).
    pub async fn build(&self, req: BuildRequest) -> Result<BuildOutput, BuildError> {
        let url = format!("{}/build", self.url);
        let body = serde_json::to_vec(&req).map_err(|e| BuildError::Internal(format!("build request: {e}")))?;
        let mut last = BuildError::Busy;
        for attempt in 0..2 {
            let mut request = self
                .client
                .post(&url)
                .bearer_auth(self.token.expose_secret())
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .timeout(BUILD_QUEUE_AND_NETWORK);
            for (name, value) in (self.trace_headers)() {
                request = request.header(name, value);
            }
            match request.body(body.clone()).send().await {
                Ok(r) if r.status().is_success() => {
                    return r
                        .json::<BuildOutput>()
                        .await
                        .map_err(|e| BuildError::Internal(format!("build reply: {e}")));
                }
                Ok(r) if r.status() == reqwest::StatusCode::SERVICE_UNAVAILABLE => last = BuildError::Busy,
                Ok(r) => return Err(BuildError::Internal(format!("builder service returned {}", r.status()))),
                Err(e) if e.is_timeout() => return Err(BuildError::Internal(format!("builder service: {e}"))),
                Err(e) => last = BuildError::Internal(format!("builder service: {e}")),
            }
            if attempt == 0 {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        Err(last)
    }
}
