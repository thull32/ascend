//! A handler's panic, through the real router and the real log format.
//!
//! This test has a binary of its own. It reads the log lines a subscriber
//! writes, and `tracing` caches each callsite's interest for the whole
//! process: beside tests running on other threads with no subscriber, the
//! request's span could be switched off under it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use jobq::job::{Failure, Job, JobId, NewJob, Stats};
use jobq::rules::{ClaimLimit, QueueName, WorkerId};
use jobq::store::{Claimed, Enqueued, Store};
use jobq::{Error, api, telemetry};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::fmt::MakeWriter;

/// A store whose `get` panics: a bug in a handler, as far as the API can tell.
struct Panicking;

#[allow(clippy::unused_async_trait_impl)] // it panics at once
impl Store for Panicking {
    async fn enqueue(&self, _: NewJob) -> Result<Enqueued, Error> {
        panic!("not used")
    }
    async fn get(&self, _: JobId) -> Result<Job, Error> {
        panic!("an invariant broke near 10.0.0.7")
    }
    async fn cancel(&self, _: JobId) -> Result<Job, Error> {
        panic!("not used")
    }
    async fn claim(
        &self,
        _: &QueueName,
        _: &WorkerId,
        _: ClaimLimit,
        _: Duration,
    ) -> Result<Claimed, Error> {
        panic!("not used")
    }
    async fn heartbeat(&self, _: JobId, _: &WorkerId, _: Duration) -> Result<Job, Error> {
        panic!("not used")
    }
    async fn complete(&self, _: JobId, _: &WorkerId, _: Value) -> Result<Job, Error> {
        panic!("not used")
    }
    async fn fail(&self, _: JobId, _: &WorkerId, _: Failure) -> Result<Job, Error> {
        panic!("not used")
    }
    async fn stats(&self, _: &QueueName) -> Result<Stats, Error> {
        panic!("not used")
    }
    async fn ping(&self) -> Result<(), Error> {
        Ok(())
    }
}

/// Log lines written to memory, for the test to read.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'w> MakeWriter<'w> for Captured {
    type Writer = Captured;
    fn make_writer(&'w self) -> Captured {
        self.clone()
    }
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

/// A handler's panic is a 500 like any other: the spec's body with nothing
/// from the panic in it, the request id, one error line with the panic's
/// message, location and backtrace under that id, the access log line, the
/// metrics. (A current-thread test: the subscriber set here is this thread's,
/// and the handler runs on it.)
#[tokio::test]
async fn a_panicking_handler_is_a_500_logged_once() {
    telemetry::install_panic_hook();
    let logs = Captured::default();
    // `telemetry::init`'s settings, writing to memory instead of stdout.
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(LevelFilter::INFO)
        .flatten_event(true)
        .with_current_span(true)
        .with_span_list(false)
        .with_writer(logs.clone())
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let app = api::router(Panicking, CancellationToken::new());
    let mut req = get(&format!("/v1/jobs/{}", JobId::new()));
    req.headers_mut()
        .insert("x-request-id", "req-panic".parse().unwrap());

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(res.headers()["x-request-id"], "req-panic");
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["error"]["code"], "internal");
    let message = body["error"]["message"].as_str().unwrap();
    assert!(
        !message.contains("invariant") && !message.contains("10.0.0.7"),
        "the 500 leaks the panic: {message}"
    );

    let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let errors: Vec<&Value> = lines.iter().filter(|l| l["level"] == "ERROR").collect();
    assert_eq!(errors.len(), 1, "want one error line:\n{text}");
    let detail = errors[0]["error"].as_str().unwrap();
    assert!(
        detail.contains("an invariant broke"),
        "no panic message: {detail}"
    );
    assert!(
        detail.contains("tests/panic.rs"),
        "no panic location: {detail}"
    );
    assert!(detail.contains("backtrace"), "no backtrace: {detail}");
    assert_eq!(errors[0]["span"]["request_id"], "req-panic");
    let access = lines
        .iter()
        .find(|l| l["message"] == "request")
        .expect("an access log line");
    assert_eq!(access["status"], 500);
    assert!(access["duration_ms"].is_number());
    assert_eq!(access["span"]["request_id"], "req-panic");

    let res = app.oneshot(get("/metrics")).await.unwrap();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let metrics = String::from_utf8(bytes.to_vec()).unwrap();
    let want = r#"jobq_http_requests_total{method="GET",route="/v1/jobs/{id}",status="500"} 1"#;
    assert!(metrics.contains(want), "missing {want} in:\n{metrics}");
}
