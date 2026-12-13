//! The HTTP API in process: requests go through the real router with
//! `tower::ServiceExt::oneshot`, on the memory store or on a store that
//! fails on purpose. No socket, no database. The conformance suite covers the
//! same ground from outside; these tests are the fast loop, and they reach
//! what the suite cannot (a store that breaks on demand).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use jobq::job::{Failure, Job, JobId, NewJob, Stats};
use jobq::rules::{ClaimLimit, QueueName, WorkerId};
use jobq::store::{Claimed, Enqueued, MemoryStore, Store};
use jobq::{Error, api};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

fn app() -> Router {
    api::router(
        MemoryStore::new(Duration::from_millis(20)),
        CancellationToken::new(),
    )
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

impl Reply {
    /// The error code of an error body.
    fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or_default()
    }

    fn message(&self) -> &str {
        self.body["error"]["message"].as_str().unwrap_or_default()
    }
}

/// Sends one request through the router, no socket involved.
async fn send(app: &Router, req: Request<Body>) -> Reply {
    let res = app
        .clone()
        .oneshot(req)
        .await
        .expect("the router is infallible");
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        headers,
        body,
    }
}

fn json_request(method: Method, uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_owned()))
        .unwrap()
}

fn post(uri: &str, body: &Value) -> Request<Body> {
    json_request(Method::POST, uri, &body.to_string())
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

async fn enqueue(app: &Router, queue: &str, body: Value) -> Value {
    let reply = send(app, post(&format!("/v1/queues/{queue}/jobs"), &body)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    reply.body
}

async fn claim_one(app: &Router, queue: &str, worker: &str) -> Value {
    let body = json!({"worker": worker, "limit": 1, "lease_seconds": 30});
    let reply = send(app, post(&format!("/v1/queues/{queue}/claim"), &body)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.body["jobs"][0].clone()
}

#[tokio::test]
async fn enqueue_creates_a_queued_job_with_defaults() {
    let app = app();
    let reply = send(
        &app,
        post("/v1/queues/emails/jobs", &json!({"payload": {"to": "ada"}})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    let job = &reply.body;
    let id = job["id"].as_str().unwrap();
    assert_eq!(reply.headers[header::LOCATION], format!("/v1/jobs/{id}"));
    assert_eq!(reply.headers[header::CONTENT_TYPE], "application/json");
    let members: Vec<_> = job
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        members.len(),
        14,
        "a job has exactly 14 members: {members:?}"
    );
    assert_eq!(job["state"], "queued");
    assert_eq!(job["payload"], json!({"to": "ada"}));
    assert_eq!(
        (
            job["attempt"].as_u64(),
            job["max_attempts"].as_u64(),
            job["priority"].as_i64()
        ),
        (Some(0), Some(5), Some(0))
    );
    for null in ["result", "last_error", "lease_expires_at", "worker"] {
        assert!(job[null].is_null(), "{null} is null on a new job");
    }
    assert_eq!(job["run_at"], job["created_at"], "one reading of the clock");
    assert_eq!(job["updated_at"], job["created_at"]);
    assert!(
        job["created_at"].as_str().unwrap().ends_with('Z'),
        "times are UTC"
    );

    let fetched = send(&app, get(&format!("/v1/jobs/{id}"))).await;
    assert_eq!(fetched.body, reply.body);
}

#[tokio::test]
async fn run_at_is_returned_in_utc_to_the_microsecond() {
    let app = app();
    let body = json!({"payload": {}, "run_at": "2031-01-02T03:04:05.123456789+02:00"});
    let job = enqueue(&app, "q", body).await;
    assert_eq!(job["run_at"], "2031-01-02T01:04:05.123456Z");
}

#[tokio::test]
async fn payload_numbers_are_kept_as_written() {
    let app = app();
    let body =
        r#"{"payload": {"id": 123456789012345678901234567890, "x": 0.10000000000000000000001}}"#;
    let reply = send(&app, json_request(Method::POST, "/v1/queues/q/jobs", body)).await;
    let text = reply.body["payload"].to_string();
    assert!(text.contains("123456789012345678901234567890"), "{text}");
    assert!(text.contains("0.10000000000000000000001"), "{text}");
}

#[tokio::test]
async fn invalid_bodies_are_400_and_name_the_member() {
    let app = app();
    let cases = [
        (r#"{"priority": 1}"#, "payload"),
        (r#"{"payload": [1]}"#, "payload"),
        (r#"{"payload": {}, "max_attempts": 21}"#, "max_attempts"),
        (r#"{"payload": {}, "max_attempts": 2.5}"#, "max_attempts"),
        (r#"{"payload": {}, "priority": true}"#, "priority"),
        (
            r#"{"payload": {}, "run_at": "2030-01-01T00:00:00"}"#,
            "run_at",
        ),
        (r#"{"payload": {}, "colour": "red"}"#, "colour"),
        (r#"{"payload": {}} {}"#, "body"),
        ("[]", "body"),
        ("", "body"),
    ];
    for (body, member) in cases {
        let reply = send(&app, json_request(Method::POST, "/v1/queues/q/jobs", body)).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(reply.code(), "invalid_request");
        assert!(
            reply.message().contains(member),
            "{body}: {:?} names {member}",
            reply.message()
        );
    }
    let stats = send(&app, get("/v1/queues/q/stats")).await;
    assert_eq!(
        stats.body["queued"], 0,
        "a rejected request creates nothing"
    );
}

#[tokio::test]
async fn bad_queue_names_are_400() {
    let app = app();
    for name in ["Upper", "-dash", "dot.ted", "sp%20ace"] {
        let reply = send(&app, get(&format!("/v1/queues/{name}/stats"))).await;
        assert_eq!(
            (reply.status, reply.code()),
            (StatusCode::BAD_REQUEST, "invalid_request"),
            "{name}"
        );
    }
}

#[tokio::test]
async fn errors_come_in_the_spec_order() {
    let app = app();
    enqueue(&app, "q", json!({"payload": {}})).await;
    let job = claim_one(&app, "q", "w1").await;
    let unknown = format!("/v1/jobs/{}/complete", JobId::new());
    let mine = format!("/v1/jobs/{}/complete", job["id"].as_str().unwrap());
    let big = format!(r#"{{"worker": "w1", "result": "{}"}}"#, "x".repeat(70_000));

    let mut text = json_request(Method::POST, &unknown, &big);
    text.headers_mut()
        .insert(header::CONTENT_TYPE, "text/plain".parse().unwrap());
    let cases = [
        (
            text,
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
        ),
        (
            json_request(Method::POST, &unknown, &big),
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
        ),
        (
            post(&unknown, &json!({"result": 1})),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            post("/v1/jobs/not-a-uuid/complete", &json!({"result": 1})),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            post("/v1/jobs/not-a-uuid/complete", &json!({"worker": "w1"})),
            StatusCode::NOT_FOUND,
            "not_found",
        ),
        (
            post(&unknown, &json!({"worker": "w1"})),
            StatusCode::NOT_FOUND,
            "not_found",
        ),
        (
            post(&mine, &json!({"worker": "w2"})),
            StatusCode::CONFLICT,
            "lease_lost",
        ),
    ];
    for (req, status, code) in cases {
        let what = format!("{} {}", req.method(), req.uri());
        let reply = send(&app, req).await;
        assert_eq!(
            (reply.status, reply.code()),
            (status, code),
            "{what}: {}",
            reply.body
        );
    }
}

#[tokio::test]
async fn a_body_of_exactly_64_kib_is_accepted() {
    let app = app();
    let body_of = |size: usize| {
        let (head, tail) = (r#"{"payload": {"pad": ""#, r#""}}"#);
        format!("{head}{}{tail}", "x".repeat(size - head.len() - tail.len()))
    };
    let at_limit = send(
        &app,
        json_request(Method::POST, "/v1/queues/q/jobs", &body_of(65_536)),
    )
    .await;
    assert_eq!(at_limit.status, StatusCode::CREATED);
    let over = send(
        &app,
        json_request(Method::POST, "/v1/queues/q/jobs", &body_of(65_537)),
    )
    .await;
    assert_eq!(
        (over.status, over.code()),
        (StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large")
    );
}

#[tokio::test]
async fn idempotency_keys() {
    let app = app();
    let keyed = |body: &str, key: &str| {
        let mut req = json_request(Method::POST, "/v1/queues/q/jobs", body);
        req.headers_mut()
            .insert("idempotency-key", key.parse().unwrap());
        req
    };
    let first = send(&app, keyed(r#"{"payload": {"order": 17}}"#, "k1")).await;
    assert_eq!(first.status, StatusCode::CREATED);
    let again = send(&app, keyed(r#"{"payload": {"order": 17}}"#, "k1")).await;
    assert_eq!(
        (again.status, &again.body),
        (StatusCode::OK, &first.body),
        "a replay returns the job"
    );
    let other = send(&app, keyed(r#"{"payload": {"order":17}}"#, "k1")).await;
    assert_eq!(
        (other.status, other.code()),
        (StatusCode::CONFLICT, "idempotency_conflict"),
        "bytes differ"
    );
    let bad = send(&app, keyed(r#"{"payload": {}}"#, "has space")).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert!(
        bad.message().starts_with("Idempotency-Key"),
        "{}",
        bad.message()
    );
    let none = send(&app, keyed(r#"{"payload": {"order": 17}}"#, "")).await;
    assert_eq!(none.status, StatusCode::CREATED, "an empty key is no key");
}

#[tokio::test]
async fn a_job_through_its_life() {
    let app = app();
    let job = enqueue(&app, "q", json!({"payload": {"n": 1}})).await;
    let id = job["id"].as_str().unwrap();
    let empty = send(
        &app,
        post(
            "/v1/queues/other/claim",
            &json!({"worker": "w", "limit": 5, "lease_seconds": 5}),
        ),
    )
    .await;
    assert_eq!(
        empty.body,
        json!({"jobs": []}),
        "an empty claim is [], never null"
    );

    let claimed = claim_one(&app, "q", "w1").await;
    assert_eq!(
        (claimed["id"].as_str(), claimed["state"].as_str()),
        (Some(id), Some("running"))
    );
    assert_eq!(
        (claimed["attempt"].as_u64(), claimed["worker"].as_str()),
        (Some(1), Some("w1"))
    );

    let beat = send(
        &app,
        post(
            &format!("/v1/jobs/{id}/heartbeat"),
            &json!({"worker": "w1", "lease_seconds": 600}),
        ),
    )
    .await;
    assert_eq!(beat.status, StatusCode::OK);
    let failed = send(
        &app,
        post(
            &format!("/v1/jobs/{id}/fail"),
            &json!({"worker": "w1", "error": "smtp"}),
        ),
    )
    .await;
    assert_eq!(
        (
            failed.body["state"].as_str(),
            failed.body["last_error"].as_str()
        ),
        (Some("queued"), Some("smtp"))
    );

    tokio::time::sleep(Duration::from_millis(30)).await; // past the 20 ms backoff
    claim_one(&app, "q", "w2").await;
    let done = send(
        &app,
        post(
            &format!("/v1/jobs/{id}/complete"),
            &json!({"worker": "w2", "result": [1]}),
        ),
    )
    .await;
    assert_eq!(done.body["state"], "succeeded");
    assert_eq!(done.body["result"], json!([1]));
    assert_eq!(
        done.body["last_error"], "smtp",
        "last_error survives success"
    );
    assert!(done.body["worker"].is_null() && done.body["lease_expires_at"].is_null());

    let cancel = send(
        &app,
        Request::delete(format!("/v1/jobs/{id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(
        (cancel.status, cancel.code()),
        (StatusCode::CONFLICT, "not_cancellable")
    );
}

#[tokio::test]
async fn unknown_routes_and_methods() {
    let app = app();
    for path in ["/", "/v1", "/v1/jobs", "/v1/jobs/x/y/z"] {
        let reply = send(&app, get(path)).await;
        assert_eq!(
            (reply.status, reply.code()),
            (StatusCode::NOT_FOUND, "not_found"),
            "{path}"
        );
    }
    let job_path = format!("/v1/jobs/{}", JobId::new());
    let cases = [
        (Method::PUT, job_path.as_str(), "DELETE,GET,HEAD"),
        (Method::GET, "/v1/queues/q/jobs", "POST"),
        (Method::POST, "/healthz", "GET,HEAD"),
    ];
    for (method, path, allowed) in cases {
        let reply = send(
            &app,
            Request::builder()
                .method(method.clone())
                .uri(path)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(
            (reply.status, reply.code()),
            (StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed")
        );
        let allow = reply.headers[header::ALLOW].to_str().unwrap();
        let mut allow: Vec<_> = allow.split(',').map(str::trim).collect();
        allow.sort_unstable();
        assert_eq!(allow.join(","), allowed, "{method} {path}");
    }
}

#[tokio::test]
async fn request_ids() {
    let app = app();
    let mine = Request::get("/healthz")
        .header("x-request-id", "req-1.a_b")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, mine).await.headers["x-request-id"], "req-1.a_b");
    let bad = Request::get("/healthz")
        .header("x-request-id", "no spaces")
        .body(Body::empty())
        .unwrap();
    let generated = send(&app, bad).await.headers["x-request-id"].clone();
    assert_ne!(generated, "no spaces");
    assert!(
        generated.to_str().unwrap().parse::<uuid::Uuid>().is_ok(),
        "{generated:?}"
    );
    let not_found = send(&app, get("/nope")).await;
    assert!(
        not_found.headers.contains_key("x-request-id"),
        "errors carry an id too"
    );
}

#[tokio::test]
async fn readyz_fails_once_shutdown_begins() {
    let shutdown = CancellationToken::new();
    let app = api::router(MemoryStore::new(Duration::from_secs(1)), shutdown.clone());
    assert_eq!(
        send(&app, get("/readyz")).await.body,
        json!({"status": "ok"})
    );
    shutdown.cancel();
    let reply = send(&app, get("/readyz")).await;
    assert_eq!(
        (reply.status, reply.code()),
        (StatusCode::SERVICE_UNAVAILABLE, "unavailable")
    );
    assert_eq!(
        send(&app, get("/healthz")).await.status,
        StatusCode::OK,
        "healthz does not care"
    );
}

#[tokio::test]
async fn metrics_count_by_route_template() {
    let app = app();
    let job = enqueue(&app, "metered", json!({"payload": {}})).await;
    send(
        &app,
        get(&format!("/v1/jobs/{}", job["id"].as_str().unwrap())),
    )
    .await;
    send(&app, get("/no/such/route")).await;
    send(
        &app,
        Request::delete("/v1/queues/metered/stats")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    send(
        &app,
        Request::delete(format!("/v1/jobs/{}", job["id"].as_str().unwrap()))
            .body(Body::empty())
            .unwrap(),
    )
    .await;

    let res = app.clone().oneshot(get("/metrics")).await.unwrap();
    assert!(
        res.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/plain")
    );
    let text =
        String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    for line in [
        r#"jobq_http_requests_total{method="POST",route="/v1/queues/{queue}/jobs",status="201"} 1"#,
        r#"jobq_http_requests_total{method="GET",route="/v1/jobs/{id}",status="200"} 1"#,
        r#"jobq_http_requests_total{method="GET",route="unmatched",status="404"} 1"#,
        r#"jobq_http_requests_total{method="DELETE",route="/v1/queues/{queue}/stats",status="405"} 1"#,
        r#"jobq_jobs_enqueued_total{queue="metered"} 1"#,
        r#"jobq_jobs_finished_total{queue="metered",state="cancelled"} 1"#,
        r#"jobq_http_request_duration_seconds_count{method="GET",route="/v1/jobs/{id}"} 1"#,
    ] {
        assert!(text.contains(line), "missing {line} in:\n{text}");
    }
    assert!(
        !text.contains(job["id"].as_str().unwrap()),
        "no ids in labels"
    );
}

/// A store whose every operation fails with the error it was built with.
struct Broken(fn() -> Error);

#[allow(clippy::unused_async_trait_impl)] // it fails at once
impl Store for Broken {
    async fn enqueue(&self, _: NewJob) -> Result<Enqueued, Error> {
        Err((self.0)())
    }
    async fn get(&self, _: JobId) -> Result<Job, Error> {
        Err((self.0)())
    }
    async fn cancel(&self, _: JobId) -> Result<Job, Error> {
        Err((self.0)())
    }
    async fn claim(
        &self,
        _: &QueueName,
        _: &WorkerId,
        _: ClaimLimit,
        _: Duration,
    ) -> Result<Claimed, Error> {
        Err((self.0)())
    }
    async fn heartbeat(&self, _: JobId, _: &WorkerId, _: Duration) -> Result<Job, Error> {
        Err((self.0)())
    }
    async fn complete(&self, _: JobId, _: &WorkerId, _: Value) -> Result<Job, Error> {
        Err((self.0)())
    }
    async fn fail(&self, _: JobId, _: &WorkerId, _: Failure) -> Result<Job, Error> {
        Err((self.0)())
    }
    async fn stats(&self, _: &QueueName) -> Result<Stats, Error> {
        Err((self.0)())
    }
    async fn ping(&self) -> Result<(), Error> {
        Err((self.0)())
    }
}

#[tokio::test]
async fn store_failures_leak_nothing() {
    let internal = || Error::Internal("connection to 127.0.0.1:5432 refused (sqlx)".into());
    let timeout = || Error::Unavailable("deadline has elapsed".into());
    for (make, status, code) in [
        (
            internal as fn() -> Error,
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
        ),
        (timeout, StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    ] {
        let app = api::router(Broken(make), CancellationToken::new());
        for req in [
            get(&format!("/v1/jobs/{}", JobId::new())),
            get("/v1/queues/q/stats"),
            get("/readyz"),
        ] {
            let what = req.uri().to_string();
            let reply = send(&app, req).await;
            assert_eq!(
                reply.status,
                if what == "/readyz" {
                    StatusCode::SERVICE_UNAVAILABLE
                } else {
                    status
                },
                "{what}"
            );
            assert_eq!(
                reply.code(),
                if what == "/readyz" {
                    "unavailable"
                } else {
                    code
                }
            );
            for word in ["127.0.0.1", "sqlx", "refused", "deadline"] {
                assert!(
                    !reply.message().contains(word),
                    "{what} leaked {word:?}: {}",
                    reply.message()
                );
            }
        }
    }
}
