---
slug: the-http-api
title: "Milestone 2: the HTTP API on an in-memory store, behind a store trait"
description: Build every jobq endpoint with axum on an in-memory store, decide how state, the store trait, extractors, the one error mapping and request ids fit together, read a failing conformance check back to the spec, reproduce four mistakes the suite catches, and review your router against the reference's.
minutes: 25
difficulty: hard
tags: [rust, capstone, axum, tower, serde, testing, languages]
---
Milestone 2 turns the domain into a service. Every endpoint of the spec, with its validation, its error format, its request ids and its 64 KiB body limit, served by axum over a store that keeps jobs in memory. The store sits behind a trait, `Store` in `src/store.rs`, and that trait is the point of doing this milestone before Postgres: you finish the whole HTTP contract, which is most of the spec, with no database to set up, and milestone 3 replaces the store without touching a handler.

You write `src/store/memory.rs` (`MemoryStore`), `src/api.rs` and the files under `src/api/` (the router, one handler per endpoint, a JSON body extractor, `ApiError` and its `IntoResponse`, and the request-id half of the `observe` middleware), and a `main` that serves `api::router(MemoryStore::new(...), ...)` on `JOBQ_ADDR` with `tokio::net::TcpListener` and `axum::serve`, taking the backoff base from `JOBQ_BACKOFF_SCALE_MS` (the suite expects 20 ms, and `make run` sets it). Read both with `std::env::var` and the spec's defaults for now; milestone 5 gathers every variable into a validated configuration. At this milestone `main` ignores `DATABASE_URL`, and `axum::serve` is fine: milestone 4 replaces it with an accept loop that has timeouts. The check is the suite's 52 HTTP tests, with your server running in another terminal:

```bash
make run                      # terminal 1
make conformance M=m2         # terminal 2
```

`App` also holds a `Metrics`. The starter's is an empty value whose `new()` works as given and records nothing until milestone 5, so the router builds from the first day; leave it alone for now.

Budget eight to twelve hours, an estimate: two to three for the store and the first endpoint, most of the rest for getting every error into the right status, in the right order, in the right shape. This milestone draws on [axum and tower](/learn/rust/services-in-rust/axum-and-tower), [serde in depth](/learn/rust/services-in-rust/serde-in-depth), [testing Rust services](/learn/rust/services-in-rust/testing-rust-services), [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary), and [async traits and lifetimes](/learn/rust/concurrency-and-async/async-traits-and-lifetimes).

## The decisions

### What does a handler share, and how does it reach the store?

The starter's `App<S>` holds the store, the metrics and the shutdown token, and the router's state is `Arc<App<S>>`: one allocation, and a reference-count increment each time a handler extracts `State`, which is the shape [axum and tower](/learn/rust/services-in-rust/axum-and-tower) recommends ("State: one value, cloned for each request"). The alternative, `#[derive(Clone)]` on a struct of handles, works as well once the store is a pool in milestone 3; with a `Mutex` inside the memory store, one `Arc` around everything is simpler.

Inside `MemoryStore`, the question is which mutex. Every method locks, reads or changes a `HashMap`, and unlocks, with no `.await` in between, so `std::sync::Mutex` is the right one, and cheaper than Tokio's. [Shared state in async](/learn/rust/concurrency-and-async/shared-state-in-async) gives the rule ("a short synchronous critical section"); the trait below enforces it, because a `std` guard held across an `.await` makes the method's future non-`Send`. Then decide what a panic under the lock means: `lock().unwrap()` turns one panicking request into every later request failing.

### Why is the store trait `impl Future + Send`, not `async fn`, and not `dyn Store`?

The handlers are generic over the store, `async fn get_job<S: Store>(...)`, and axum requires a handler's future to be `Send`, because the server runs it on any worker thread. With `async fn` in the trait, the caller knows nothing about whether the method's future is `Send`, and the handler does not compile:

```rust fails
use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::routing::get;

pub trait Store: Send + Sync + 'static {
    async fn count(&self) -> u64;
}

async fn count<S: Store>(State(store): State<Arc<S>>) -> String {
    store.count().await.to_string()
}

pub fn router<S: Store>(store: S) -> Router {
    Router::new()
        .route("/count", get(count::<S>))
        .with_state(Arc::new(store))
}
```

```text
error[E0277]: the trait bound `fn(State<Arc<S>>) -> impl Future<Output = String> {count::<S>}: Handler<_, _>` is not satisfied
   --> src/lib.rs:17:30
    |
 17 |         .route("/count", get(count::<S>))
    |                          --- ^^^^^^^^^^ the trait `Handler<_, _>` is not implemented for fn item `fn(State<Arc<S>>) -> impl Future<Output = String> {count::<S>}`
    |                          |
    |                          required by a bound introduced by this call
    |
    = note: Consider using `#[axum::debug_handler]` to improve the error message
```

axum's message names `Handler`, not `Send`; that is the usual shape of this error, and the reason to recognise it. The fix the starter uses is the first answer of [async traits and lifetimes](/learn/rust/concurrency-and-async/async-traits-and-lifetimes) ("`async fn` in traits, and the `Send` gap"): write the bound into the trait, and keep `async fn` in the implementations.

```rust
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::extract::State;
use axum::routing::get;

pub trait Store: Send + Sync + 'static {
    fn count(&self) -> impl Future<Output = u64> + Send;
}

async fn count<S: Store>(State(store): State<Arc<S>>) -> String {
    store.count().await.to_string()
}

pub fn router<S: Store>(store: S) -> Router {
    Router::new()
        .route("/count", get(count::<S>))
        .with_state(Arc::new(store))
}

pub struct Memory(AtomicU64);

impl Store for Memory {
    async fn count(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}
```

Why not `Arc<dyn Store>`? A trait whose methods return `impl Future` is not dyn-compatible, so `dyn` means boxing every future, by hand or with `async-trait`: an allocation per call, about 7 ns in that lesson's measurement, nothing next to a database round trip. The real reasons are elsewhere. Nothing in `jobq` chooses a store at run time: `main` builds one, tests build another, and generics give each its own router with no indirection. And the `Send` bound now sits on the trait, so a non-`Send` implementation is rejected where it is written, not at a distant `route()`. What generics cost is compile time and a type parameter on every handler; [traits, generics and dyn](/learn/rust/traits-and-api-design/traits-generics-and-dyn), "When `dyn` wins", has the cases where that trade reverses, such as plugins chosen by configuration.

### In what order is a bad request checked, and who decides?

The spec: when a request has several problems, report the first in the order 415, 413, 400, 404, 409. Most of that order falls out of axum, if you let it. Extractors run in argument order before the handler, and the one that consumes the body (`FromRequest`) must be the last argument. So the body extractor decides 415, 413 and 400, in that order, before your handler runs; the handler decides 404 and 409, because only the store knows whether the job exists and who holds it.

`axum::Json` will not do. It answers in plain text, sends 422 for a well-formed body of the wrong shape where the spec wants 400, and accepts `+json` media types the spec does not; [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary), "Extractor rejections bypass your error type", shows the same problem. The starter's `JsonBody<T>` is your own `FromRequest`: check the `Content-Type` (415), read the bytes under the router's `DefaultBodyLimit` (413), then insist on one JSON object and decode it with `serde_path_to_error`, so that the 400's message names the member at fault ([serde in depth](/learn/rust/services-in-rust/serde-in-depth), "Which field failed"). It keeps the raw bytes too, because an idempotency key's fingerprint is the SHA-256 of exactly what was sent.

The job id in the path is the subtle one. The spec makes an id that is not a UUID a 404, and puts 400 before 404. If the path is parsed by an extractor, a malformed id is decided before the body is read. The starter leaves room for the handler to parse it when it chooses.

### Where is a status chosen, and where is the cause logged?

In one place each. Handlers return `Result<Response, ApiError>` and use `?`; `ApiError` wraps `jobq::Error` and adds what only HTTP can get wrong (no route, wrong method, wrong media type, too large); its `IntoResponse` is the only `match` from error to status and code. That match names every variant of `jobq::Error`, with no wildcard, so a variant added in milestone 3 is a compile error here until someone decides its status. A 500 gets fixed text, and so, from milestone 5, does a handler that panics: the spec answers it 500 `internal` like any other unexpected failure, and the starter's README asks for a `CatchPanicLayer` inside `observe` to do it. The cause is not logged inside `into_response`; it rides out on the response's extensions, and the `observe` middleware logs it once, with the request's id, in milestone 5. That is the pattern [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary) recommends in "Log once, at the boundary, with the whole chain".

### Does every response carry a request id, including the ones axum writes?

Unknown paths and wrong methods never reach a handler. `Router::fallback` and `Router::method_not_allowed_fallback` let you answer them in the error format (axum still adds the `Allow` header to a 405). The request id must reach those responses too, so the `observe` middleware has to wrap the fallback as well as the routes. [axum and tower](/learn/rust/services-in-rust/axum-and-tower) covers both halves of this: "Order: the last `.layer` is the outermost", and "`route_layer`: only when a route matched". Accept the client's `X-Request-Id` only if it follows the spec's rule (1 to 128 of `A-Z a-z 0-9 . _ -`); anything else could forge or garble log lines, so generate a fresh one.

### How do you test a handler without a socket?

A `Router` is a tower `Service`, so a test builds a request and calls `ServiceExt::oneshot` on it ([testing Rust services](/learn/rust/services-in-rust/testing-rust-services), "Handlers without a socket: `oneshot`"). The reference's 14 handler tests run in 0.03 s; the suite's 52 take 2.7 s and need a server. More important than speed, in-process tests reach what the suite cannot: a store that fails on demand, which is how you check now that a 500 leaks nothing, before a real database exists to fail.

## Working through it

A sensible order, each step with its check. To run one class of the suite rather than all of it, go to the suite's directory (`cd ../../conformance` from your project) and name it:

```bash
JOBQ_URL=http://127.0.0.1:8080 python3 -m unittest -v m2_http.EnqueueTest
```

```text
test_enqueue_with_every_member (m2_http.EnqueueTest.test_enqueue_with_every_member) ... ok
…
test_times_are_rfc3339_utc (m2_http.EnqueueTest.test_times_are_rfc3339_utc) ... ok

----------------------------------------------------------------------
Ran 8 tests in 0.020s

OK
```

1. **`MemoryStore`**, with a few `#[tokio::test]`s of your own: enqueue then get, a claim in claim order, an idempotency key replayed and conflicting. Done when they pass.
2. **The skeleton**: `router()` with `/healthz` and `observe` reduced to passing the request on, `main` serving it. `curl -i 127.0.0.1:8080/healthz` answers 200.
3. **Enqueue and get**, with `JsonBody` and the job's JSON (all 14 members, `null` where they do not apply, times in UTC). `m2_http.EnqueueTest` passes.
4. **`ApiError`'s `IntoResponse`**, then `m2_http.ValidationTest` and `m2_http.BodyTest`. This is the longest step.
5. **The other endpoints**: claim, heartbeat, complete, fail, cancel, stats, readyz. `ClaimTest`, `LeaseTest`, `BackoffTest`, `CancelTest`, `StatsTest`, `HealthTest`.
6. **Fallbacks and request ids**: `RoutingTest`, `RequestIdTest`.
7. **Idempotency keys**: `IdempotencyTest`. Then the whole file, ten times.

### Reading a failing check

From a copy of the reference with one change: `JsonBody` reads the body first and checks the `Content-Type` after. Every 415 test still passes, because a small body is read without trouble and then refused. One test fails:

```text
FAIL: test_errors_are_checked_in_the_spec_order (m2_http.ValidationTest.test_errors_are_checked_in_the_spec_order)
----------------------------------------------------------------------
Traceback (most recent call last):
  File "…/conformance/m2_http.py", line 192, in test_errors_are_checked_in_the_spec_order
    self.assertError(self.client.post(unknown, raw=big, content_type="text/plain"), 415,
…
AssertionError: 415 before 413: POST /v1/jobs/70981794-38f5-4711-a068-502c7e403ddc/complete answered 413, want 415. Body: {"error":{"code":"payload_too_large","message":"the body must be at most 64 KiB"}}
```

Read it from the end. The body is in the spec's error format with a sensible code, so the mapping is fine. The status is a real one, 413, so the size check works. "415 before 413" is the assertion's label, and the test's name says what it is about: order. Line 192 shows the request: a `complete` for an unknown job, declared as `text/plain`, with a 70,000-byte body, which breaks three rules at once. The test is the spec's sentence turned into requests, one per adjacent pair: *When a request has several problems, the first in this order is reported: 415, 413, 400, 404, 409* ("Requests and errors"). An extractor that touches the body before the headers cannot honour the first pair.

## The traps

Four mistakes that look reasonable and pass a quick `curl`, each made in a copy of the reference serving milestone 2 on the memory store, with what the suite printed.

**A body struct without `deny_unknown_fields`.** serde ignores members it does not know by default, which is what most APIs want and what this spec forbids ("no silent ignoring"). Two subtests fail, and the second is the expensive one: the bad request created a job.

```text
FAIL: test_bad_enqueue_bodies_are_400 (m2_http.ValidationTest.test_bad_enqueue_bodies_are_400) [unknown member]
AssertionError: unknown member: POST /v1/queues/t-zj7260qolr1f/jobs answered 201, want 400. Body: {"id":"01a27007-…","queue":"t-zj7260qolr1f","state":"queued",…
FAIL: test_bad_enqueue_bodies_are_400 (m2_http.ValidationTest.test_bad_enqueue_bodies_are_400)
AssertionError: 1 != 0 : a rejected request creates nothing
```

**The id as a typed path.** `Path(id): Path<JobId>` is the usual way to read an id in axum, and it moves the decision to an extractor whose rejection is axum's own:

```text
FAIL: test_get_unknown_or_malformed_id_is_404 (m2_http.EnqueueTest.test_get_unknown_or_malformed_id_is_404)
AssertionError: GET /v1/jobs/not-a-uuid: GET /v1/jobs/not-a-uuid answered 400, want 404. Body: Invalid URL: Cannot parse `id` with value `not-a-uuid`: UUID parsing failed: invalid character: found `n` at 0
```

Wrong status, and plain text instead of the error format.

**`route_layer` for the middleware.** `observe` reads the matched route template, and the axum lesson says to use `route_layer` for middleware that needs the matched route. Here that is the wrong rule to apply: `route_layer` does not wrap the fallback, so the 404 for an unknown path goes out without an id, and only that one (the 405 still has one, because the method router answers it inside the route):

```text
FAIL: test_on_every_kind_of_response (m2_http.RequestIdTest.test_on_every_kind_of_response) [GET /no/such/route -> 404]
AssertionError: Regex didn't match: '^[A-Za-z0-9._-]{1,128}$' not found in '' : GET /no/such/route (404) has an X-Request-Id
```

The reference uses `.layer` and labels a response that matched no route `unmatched` itself.

**Fingerprinting what you parsed.** Hashing `serde_json::to_string(&payload)` instead of the request's bytes feels more robust ("the same job is the same job"). It answers 200 where the spec wants 409, twice: a body with a different `priority` has the same payload, and a body that differs only in whitespace re-serialises identically.

```text
FAIL: test_same_key_different_body_is_409 (m2_http.IdempotencyTest.test_same_key_different_body_is_409) [another priority]
AssertionError: another priority: POST /v1/queues/t-2hy5jltj3nsc/jobs answered 200, want 409. …
FAIL: test_same_key_different_body_is_409 (m2_http.IdempotencyTest.test_same_key_different_body_is_409) [only whitespace differs]
AssertionError: only whitespace differs: POST /v1/queues/t-2hy5jltj3nsc/jobs answered 200, want 409. …
```

The spec chose byte-for-byte on purpose: a server that normalises has to promise which normalisation, forever.

## Build it first. Then come back.

Build until `make conformance M=m2` is green ten times, `make lint` is clean and your own `oneshot` tests cover the paths the suite cannot reach. Write your note, then read on.

## Reviewing against the reference

**The layers, and the comment that says how to read them.** `observe` is applied last, so it is outermost: it sees every response, the fallback's and the panic net's included. The body limit is a `DefaultBodyLimit`, which only sets the limit `Bytes` enforces when it buffers; that is enough here because `JsonBody` is the only reader of bodies.

```rust repo:capstones/rust/reference/src/api.rs
        // axum answers these two itself, with an empty body; the spec wants
        // its error format. axum still adds the `Allow` header to a 405.
        .fallback(|| async { error::ApiError::NoRoute })
        .method_not_allowed_fallback(|| async { error::ApiError::MethodNotAllowed })
        // Layers wrap what is above them: `observe` is outermost, so it sees
        // every response, the panic net's included.
        .layer(CatchPanicLayer::custom(error::panicked))
        .layer(RequestBodyTimeoutLayer::new(BODY_TIMEOUT))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn_with_state(
            app.clone(),
            observe::observe::<S>,
        ))
        .with_state(app)
```

The panic net's place is a decision of its own. Inside `observe`, a panic becomes a 500 that `observe` then logs, counts and stamps with the request id like any other; outside it, the panicking request would get no access-log line and no metrics count. The reference's 500 for a panic also carries the location and backtrace to that one log line: a panic hook installed by `main` keeps them for a panic inside a request's span instead of printing them to stderr, and the panic net takes them on the same thread.

```rust repo:capstones/rust/reference/src/api/error.rs
    let trace = crate::telemetry::take_request_panic().unwrap_or_default();
    ApiError::Panicked(format!("{message}{trace}")).into_response()
```

That is milestone 5's work ([production readiness](/learn/rust/capstone/production-readiness)); at this milestone, keep the net's place in mind when you write the layers.

**The body extractor, in the spec's order.** Headers first, then the bytes, with the rejection's own status deciding between 413 and 400, then the decode.

```rust repo:capstones/rust/reference/src/api/extract.rs
    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        if !declares_json(req.headers()) {
            return Err(ApiError::UnsupportedMediaType);
        }
        // `Bytes` honours the router's `DefaultBodyLimit`, and says 413 when
        // the body is over it.
        let bytes = Bytes::from_request(req, state).await.map_err(|rejection| {
            if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                ApiError::PayloadTooLarge
            } else {
                ApiError::Job(Error::invalid("body", rejection.body_text()))
            }
        })?;
        let value = decode(&bytes)?;
        Ok(JsonBody { value, bytes })
    }
```

**The id, parsed when the handler asks.** `JobPath` extracts the raw segment and never rejects; `id()` turns a bad one into 404, and handlers call it after their body is decoded.

```rust repo:capstones/rust/reference/src/api/extract.rs
impl JobPath {
    /// The job's id. An id that is not a UUID names no job: 404, not 400.
    pub(super) fn id(&self) -> Result<JobId, ApiError> {
        self.0
            .parse()
            .map_err(|_| ApiError::NoSuchJob(self.0.clone()))
    }
}
```

This is the choice a competent engineer could make differently: a `Path<JobId>` whose rejection is mapped to 404 reads better in every handler signature. It would cost the order in one case the suite does not test, a malformed id with a bad body, which would then be 404 instead of 400. The reference's own handler tests include exactly that request, which is how a team keeps an edge the shared suite does not cover.

**The message, decided once.** A 500 says "internal error"; every other status explains itself to the client; anything server-side carries its cause chain to the log as a `Report` extension, never in the body.

```rust repo:capstones/rust/reference/src/api/error.rs
        let message = if status == S::INTERNAL_SERVER_ERROR {
            INTERNAL.to_owned()
        } else {
            self.to_string()
        };
```

**A poisoned lock is not fatal.** If a handler panicked while holding the memory store's lock, the next `lock()` would return `Err`. The reference takes the data anyway, and says why:

```rust repo:capstones/rust/reference/src/store/memory.rs
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic while the lock was held leaves at worst one job half
        // changed; refusing every later request would be worse.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
```

Since the transitions check before they write, "half changed" is unlikely, and for a store that lives as long as the process this is the right call. A store holding data with cross-record invariants might rather crash and restart.

**Tests through the real router.** `tests/api.rs` sends every request through `api::router` with `oneshot`, including a `Broken` store whose every method fails, to prove that a 500's message names nothing internal:

```rust repo:capstones/rust/reference/tests/api.rs
async fn send(app: &Router, req: Request<Body>) -> Reply {
    let res = app
        .clone()
        .oneshot(req)
        .await
        .expect("the router is infallible");
```

### The same milestone in Go

The Go reference serves the same routes with `net/http`'s `ServeMux` and maps errors in one function, `writeError`, called by an adapter around every handler. The contrast is in what happens to an error nobody planned for. Go's `switch` starts from a default:

```go repo:capstones/go/reference/internal/api/respond.go
	status, code, message := http.StatusInternalServerError, "internal", "internal error"
	switch {
	case errors.Is(err, job.ErrNotFound):
		status, code, message = http.StatusNotFound, "not_found", err.Error()
```

A new sentinel nobody adds to the switch becomes a 500, safely and silently. In Rust the `match` on `jobq::Error` has no default inside the crate, so the same omission does not compile. Go's default fails safe; Rust's match cannot forget a case. Go's store is also an interface with a `context.Context` on every method, where Rust cancels by dropping the future; the [Go track's lesson on this milestone](/learn/go/capstone/the-http-api) has its side.

## Self-review checklist

- [ ] Every endpoint, status and code in the spec's tables, and every error body in `{"error": {"code", "message"}}` with `Content-Type: application/json` (SPEC "Errors").
- [ ] 415, 413, 400, 404, 409 in that order, for every endpoint with a body (`test_errors_are_checked_in_the_spec_order`).
- [ ] Every body struct has `deny_unknown_fields`, and its fields are the validated types of `rules.rs`.
- [ ] A malformed job id is 404, in the error format; a malformed queue name is 400.
- [ ] Exactly 65,536 bytes is accepted; 65,537 is 413.
- [ ] The idempotency fingerprint is over the raw request bytes, and a request that fails validation records nothing.
- [ ] One `IntoResponse` chooses every status; it has no wildcard over `jobq::Error`; a 500's message is fixed text and its cause goes into the response's extensions, not the body.
- [ ] Unknown routes and wrong methods answer in the error format, and a 405 has an `Allow` header.
- [ ] Every response, 404 fallback included, has a valid `X-Request-Id`; a client's id is echoed only if it follows the rule.
- [ ] `MemoryStore` never holds its lock across an `.await`, and its methods' futures are `Send` because the trait says so.
- [ ] Handler tests with `oneshot` cover a failing store, which the suite cannot.
- [ ] `make conformance M=m2` green ten times; `make lint` clean.

## Senior signals

- You let the framework's evaluation order enforce a contract's error order, and know which check must move out of an extractor to keep it.
- You can explain why a generic store trait declares `impl Future + Send`, and when `dyn` with boxed futures would be the better trade.
- You recognise axum's "`Handler` is not implemented" as a `Send` or extractor problem, not a routing one.
- You put every status decision in one exhaustive `match`, keep 5xx text fixed, and log a failure once, with its request id.
- You check which requests a middleware actually wraps, and test the responses the framework writes for you.
- You hash what the client sent, not what you parsed, when the contract is about the request.
- You write in-process handler tests for the failures an outside suite cannot produce.

## Check yourself

```quiz
- q: >-
    A colleague wraps the router with .route_layer(observe) instead of .layer(observe), because observe reads MatchedPath. What does the suite report?
  options: ["Unknown routes answer 404 without an X-Request-Id", "Nothing: every response still gets an X-Request-Id", "Every request is counted as route unmatched", "Wrong methods answer 404 instead of 405"]
  answer: 0
  explanation: >-
    route_layer wraps only the routes, not the fallback, so the 404 for a path that matches nothing is produced outside the middleware and has no X-Request-Id; RequestIdTest's test_on_every_kind_of_response fails on GET /no/such/route. The 405 still gets one, because the method router answers it inside a matched route, and matched routes still see their template.
- q: >-
    get_job takes `Path(id): Path<JobId>` and the router has no special handling for its rejection. What does `GET /v1/jobs/not-a-uuid` return?
  options: ["500, because the handler never ran", "404 not_found in the error format", "400 with axum's plain-text message", "422 with a JSON body naming the id"]
  answer: 2
  explanation: >-
    The Path extractor fails before the handler runs, and its rejection is its own response: 400 with text such as "Invalid URL: Cannot parse `id`...". The spec says an id that is not a UUID names no job, so 404, in the error format; test_get_unknown_or_malformed_id_is_404 fails on both counts. Rejections are responses, not errors, so nothing becomes a 500.
- q: |-
    Does this compile, given a store trait whose `get` is declared `fn get(&self, id: u64) -> impl Future<Output = Option<String>> + Send`?

    ```rust fails
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::Duration;

    pub trait Store: Send + Sync + 'static {
        fn get(&self, id: u64) -> impl Future<Output = Option<String>> + Send;
    }

    pub struct Memory {
        jobs: Mutex<HashMap<u64, String>>,
    }

    impl Store for Memory {
        async fn get(&self, id: u64) -> Option<String> {
            let jobs = self.jobs.lock().unwrap();
            tokio::time::sleep(Duration::from_millis(1)).await; // simulated latency
            jobs.get(&id).cloned()
        }
    }
    ```
  options: ["No: an async fn cannot implement a trait method at all", "Yes, but it deadlocks the first time two requests overlap", "No: the future holds a std MutexGuard across an .await", "Yes: an async fn may implement an impl Future method"]
  answer: 2
  explanation: >-
    rustc reports "future cannot be sent between threads safely" at the impl: std::sync::MutexGuard is not Send, and it is alive across the await, so the async fn's future is not Send and does not meet the trait's + Send. That is the trait doing its job, at the implementation. Implementing an impl Future method with async fn is allowed, and the fix is to drop the guard before awaiting.
- q: >-
    For 500s, a teammate replaces the fixed "internal error" message with the error's full source chain, "so clients can send us useful bug reports". What is the review comment?
  options: ["Fine, as long as the chain is also logged at level error", "The chain goes to the log through the extensions, never the body", "Only include the chain when the request has a request id", "Use 503 instead, so that clients know they may retry"]
  answer: 1
  explanation: >-
    The source chain of an Internal error is the database driver's text: addresses, users, SQL. The spec fixes a 500's message, and milestone 5's suite checks that nothing leaks. The client's bug report should quote the X-Request-Id, which finds the one log line that has the chain. 503 means the client may retry, which is a different claim about the failure.
- q: >-
    Your enqueue fingerprints an idempotency key with SHA-256 of serde_json::to_string(&payload). A client sends the same key and payload with priority 1 instead of 0. What happens?
  options: ["400, because the priority changed under the same key", "409 idempotency_conflict, as the spec requires", "201 with a second job, since the bodies differ", "200 with the original job, which still has priority 0"]
  answer: 3
  explanation: >-
    The payload alone hashes the same, so the store finds the key with a matching fingerprint and returns the original job, 200, where the spec wants 409 for any body that is not byte-for-byte identical. The suite's test_same_key_different_body_is_409 fails on "another priority" and on "only whitespace differs". Fingerprint the raw request bytes the extractor kept.
- q: >-
    Why does the reference's Store trait declare each method as `fn ... -> impl Future<Output = ...> + Send` instead of `async fn`?
  options: ["So generic handlers can rely on the store's futures being Send", "Because async fn in traits is unstable on Rust 1.98", "Because axum requires every trait method to be a plain fn", "So that the trait can be used as dyn Store without boxing"]
  answer: 0
  explanation: >-
    With async fn, a caller generic over S: Store cannot know that S's futures are Send, and axum needs a handler's future to be Send, so the router does not compile (axum reports that Handler is not implemented). Writing + Send into the trait gives callers the guarantee and checks it at each implementation. async fn in traits has been stable since 1.75, and neither form makes the trait dyn-compatible.
```
