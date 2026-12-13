---
slug: errors-at-the-boundary
title: "Errors at the boundary: one IntoResponse, logged once, nothing leaked"
description: Design the one place where an axum service's errors become HTTP responses, the way production Rust services do it, by reading this app's AppError critically and fixing what a reviewer would push on.
minutes: 50
difficulty: medium
tags: [rust, errors, axum, http, tracing, api-design, languages]
---
In a Python service, the boundary between "something failed" and "the client gets a response" is usually a set of `except` blocks in each view:

```python
@app.get("/orders/{order_id}")
def get_order(order_id: int):
    try:
        return repo.find(order_id)
    except Exception as e:
        logger.exception("get_order failed")
        raise HTTPException(status_code=500, detail=str(e))
```

Ported to axum in the first month, the shape survives. Each handler turns its own errors into a status and a string, and logs on the way. This is the core of the program, run through `tower::ServiceExt::oneshot` (the whole file is in `solutions/examples`):

```rust
async fn get_order(
    State(store): State<Arc<Store>>,
    Path(id): Path<u64>,
) -> Result<Json<Order>, (StatusCode, String)> {
    let order = store.find(id).await.map_err(|e| {
        tracing::error!("get_order failed: {e}");
        (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    })?;
    Ok(Json(order))
}

async fn cancel_order(
    State(store): State<Arc<Store>>,
    Path(id): Path<u64>,
) -> Result<StatusCode, (StatusCode, String)> {
    match store.find(id).await {
        Ok(_) => Ok(StatusCode::NO_CONTENT),
        Err(StoreError::NoRow(_)) => Err((StatusCode::NOT_FOUND, "order not found".into())),
        Err(e) => {
            tracing::error!("cancel_order failed: {e}");
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "something went wrong".into(),
            ))
        }
    }
}
```

```text
ERROR get_order failed: no row for order 7
GET /orders/7 -> 500 Internal Server Error [text/plain; charset=utf-8] no row for order 7
POST /orders/7/cancel -> 404 Not Found [text/plain; charset=utf-8] order not found
GET /orders/abc -> 400 Bad Request [text/plain; charset=utf-8] Invalid URL: Cannot parse `abc` to a `u64`
ERROR find failed: query failed: connection to 10.0.4.7:5432 refused (user orders_rw) (sql: SELECT id, total_cents FROM orders WHERE id = $1)
ERROR get_order failed: query failed: connection to 10.0.4.7:5432 refused (user orders_rw) (sql: SELECT id, total_cents FROM orders WHERE id = $1)
GET /orders/1 -> 500 Internal Server Error [text/plain; charset=utf-8] query failed: connection to 10.0.4.7:5432 refused (user orders_rw) (sql: SELECT id, total_cents FROM orders WHERE id = $1)
```

Every line of that output is a review comment.

1. **The same failure has two statuses.** A missing order is a 500 from `get_order` and a 404 from `cancel_order`, because each handler decided for itself. Add a tenth handler and there are ten opinions.
2. **The 500 hands the client a database address, a user name and the SQL.** `e.to_string()` is the store's `Display`, written for an operator. It is now part of your public API, and someone will parse it.
3. **Logged at every layer, never with the request.** The query failure is logged twice (store, then handler), a client's typo once at ERROR, and no line says which request, user or route failed.
4. **The body is plain text with no code.** A client that wants to tell "not found" from "broken" has to match on English.
5. **`/orders/abc` never reached your code.** The `Path` extractor rejected it with its own plain-text 400, so even a perfect error type would not have shaped that response.

The rest of this lesson builds the alternative in the order a reviewer asks for it: one error type and one `IntoResponse`, a body with a stable code, status codes that carry a decision, one log line with the whole cause chain, retryability as part of the contract, and extractor rejections brought into the same shape. It builds on the lesson on [library errors with `thiserror`](/learn/rust/errors-and-types/library-errors-with-thiserror) (how the domain enum is shaped) and the lesson on [application errors with `anyhow`](/learn/rust/errors-and-types/application-errors-with-anyhow) (the opaque report and its context chain). The language-neutral half of this subject, the error taxonomy, pagination and versioning, is in [API and error design](/learn/senior-craft/software-craft/api-and-error-design); this lesson goes deeper on the Rust side.

## The idiom: one error type, one `IntoResponse`

The domain module knows what went wrong and nothing about HTTP:

```rust
#[derive(Debug, thiserror::Error)]
pub enum OrderError {
    #[error("order {0} not found")]
    NotFound(u64),
    #[error("order {0} has already shipped")]
    AlreadyShipped(u64),
    #[error("the order store is at capacity")]
    Busy { retry_after: Duration },
    #[error("internal error")]
    Internal(#[source] anyhow::Error),
}

impl OrderError {
    /// Part of the contract: `Some` means the same request can succeed
    /// later, unchanged; `None` means repeating it will fail the same way.
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            OrderError::Busy { retry_after } => Some(*retry_after),
            OrderError::NotFound(_)
            | OrderError::AlreadyShipped(_)
            | OrderError::Internal(_) => None,
        }
    }
}
```

The HTTP module owns the only mapping, and the handler is two lines of `?`:

```rust
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self {
            ApiError::BadPath(r) => (r.status(), "bad_request", r.body_text()),
            ApiError::Order(e) => match e {
                OrderError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found", e.to_string()),
                OrderError::AlreadyShipped(_) => {
                    (StatusCode::CONFLICT, "already_shipped", e.to_string())
                }
                OrderError::Busy { .. } => {
                    (StatusCode::SERVICE_UNAVAILABLE, "busy", e.to_string())
                }
                // A fixed string: the cause goes to the log, never here.
                OrderError::Internal(_) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "internal error".to_string(),
                ),
            },
        };
        let mut res = (status, Json(ErrorBody { code, message })).into_response();
        if let ApiError::Order(e) = self {
            if let Some(wait) = e.retry_after() {
                let secs = wait.as_secs().max(1);
                res.headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from(secs));
            }
            if status.is_server_error() {
                res.extensions_mut().insert(Report(Arc::new(e)));
            }
        }
        res
    }
}
```

```rust
async fn cancel(
    State(orders): State<Arc<Orders>>,
    path: Result<Path<u64>, PathRejection>,
) -> Result<Json<Order>, ApiError> {
    let Path(id) = path?;
    Ok(Json(orders.cancel(id)?))
}
```

```text
POST /orders/1/cancel -> 200 OK {"id":1,"shipped":false}
POST /orders/7/cancel -> 404 Not Found {"code":"not_found","message":"order 7 not found"}
POST /orders/2/cancel -> 409 Conflict {"code":"already_shipped","message":"order 2 has already shipped"}
POST /orders/abc/cancel -> 400 Bad Request {"code":"bad_request","message":"Invalid URL: Cannot parse `abc` to a `u64`"}
ERROR request failed method=POST path="/orders/1/cancel" status=503 error.chain="the order store is at capacity"
POST /orders/1/cancel -> 503 Service Unavailable retry-after: 2 {"code":"busy","message":"the order store is at capacity"}
ERROR request failed method=POST path="/orders/1/cancel" status=500 error.chain="internal error: loading order 1: connecting to 10.0.4.7:5432 as orders_rw: connection refused"
POST /orders/1/cancel -> 500 Internal Server Error {"code":"internal","message":"internal error"}
```

Each failure now has one status, one machine code, a message written for the client, and, when it is the server's fault, exactly one log line carrying the whole cause chain. The 500's body names nothing internal; the operator's line names everything.

## Why axum makes this the natural shape

axum's `error_handling` module documentation states the model in its first section: every service in axum has `Infallible` as its error type, because an error that reached hyper would drop the connection without a response. So there is no "exception" path. A handler's return type must implement `IntoResponse`, and axum-core implements it for `Result<T, E>` whenever both `T` and `E` do: `Ok` becomes `T`'s response, `Err` becomes `E`'s. An error is a value that knows how to become a response.

Three consequences follow.

- **The compiler enforces the boundary.** A handler cannot return an error that has no response, so "forgot to catch it" is not a state a Rust service can be in. What it can do is give *every* error the same useless response, which is why the mapping deserves design.
- **`?` in a handler is a conversion into your type.** `orders.cancel(id)?` calls `From<OrderError> for ApiError`, and `path?` calls `From<PathRejection> for ApiError` ([errors as values](/learn/rust/errors-and-types/errors-as-values) traces the expansion). The handler states its happy path; the `From` impls state which errors it can produce.
- **The domain cannot depend on HTTP, by construction.** In this repository `AppError` lives in `crates/core`, whose `Cargo.toml` does not list axum, so a `StatusCode` in the domain is a compile error, not a code-review rule. The HTTP crate cannot `impl IntoResponse for AppError` either (both are foreign there), which is why it wraps it in `ApiError(pub AppError)`; [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) covers that orphan-rule newtype. The domain stays reusable by a job worker or a CLI that has no idea what a 409 is.

Traced for the request that hits the broken store, one step at a time:

| Step | Where | Value | What converts it |
|---|---|---|---|
| 1 | `connect()` | `Err(io::Error)`: "connection refused" | `.context(..)`, `.with_context(..)` wrap it in an `anyhow::Error` with two layers |
| 2 | `?` in `Orders::cancel` | `OrderError::Internal(anyhow)` | `From<anyhow::Error> for OrderError` |
| 3 | `?` in the handler | `ApiError::Order(Internal(..))` | `From<OrderError> for ApiError` |
| 4 | axum, after the handler returns | a `Response`: 500, fixed JSON body, `Report` in its extensions | `Result::into_response`, then `ApiError::into_response` |
| 5 | `log_failures`, on the way out | one ERROR line, `error.chain` with all four messages | `chain` walks `source()` |

## This app's boundary, read like a reviewer

`crates/core/src/error.rs` opens with the rule: variants are semantic, "what went wrong for the caller", not "which library failed". `crates/api/src/error.rs` holds the only mapping. Its core, from the repository:

```rust repo:crates/api/src/error.rs
let status = match &e {
    AppError::Validation(_) => StatusCode::UNPROCESSABLE_ENTITY,
    AppError::Unauthorized => StatusCode::UNAUTHORIZED,
    AppError::Forbidden => StatusCode::FORBIDDEN,
    AppError::NotFound(_) => StatusCode::NOT_FOUND,
    AppError::Conflict(_) => StatusCode::CONFLICT,
    AppError::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
    AppError::AiDisabled | AppError::Unavailable { .. } => StatusCode::SERVICE_UNAVAILABLE,
    AppError::AiUpstream(_) => StatusCode::BAD_GATEWAY,
    AppError::Database(_) | AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
};
// Internal details are logged, never returned.
let message = match &e {
    AppError::Database(inner) => {
        tracing::error!(error = %inner, "database error");
        "internal error".to_string()
    }
    AppError::Internal(inner) => {
        tracing::error!(error = %inner, "internal error");
        "internal error".to_string()
    }
    other => other.to_string(),
};
```

What it gets right is most of this lesson: one mapping, whose status `match` is exhaustive with no `_` arm (a new variant fails the build until someone picks its status), a stable `code()` per variant, a fixed message for the 500s, `Retry-After` driven by a field on the variant, and extractors (`CurrentUser`, `AppJson`) whose `Rejection` is `ApiError`, so authentication failures speak the same dialect. The [API and error design](/learn/senior-craft/software-craft/api-and-error-design) lesson lists every error a client of this API can see.

It also makes trade-offs, each defensible, each something a reviewer could push on:

| Decision in the code | Why it is defensible | The push |
|---|---|---|
| `Internal(String)`, filled by `From<anyhow::Error>` with `format!("{e:#}")` | The chain is flattened into one string at conversion, so every log formatter prints all of it (see the JSON formatter below) | Structure is gone: no `source()`, no downcast, no backtrace. `AppError::internal(e: impl Display)` keeps only the outermost message of an error that does not print its sources |
| Logging inside `into_response` | The log line is emitted inside the request span, so it carries `request_id` | A conversion with a side effect. The `TraceLayer` in `app.rs` also logs every 5xx at ERROR, so each 500 is two ERROR lines (traced below) |
| `AppError::Database(DbErr)` is always a 500 | A query that failed is usually a bug or an outage | `DbErr::ConnectionAcquire(Timeout)` is the pool saying "busy": a 503 with `Retry-After` tells clients to back off, a 500 tells them nothing |
| `other => other.to_string()` for every 4xx message | The `#[error]` strings were written for clients | The default arm is a promise about future variants. A variant whose `Display` embeds a library error would ship that text to clients without a compile error |
| `AppError::ai_upstream(public, detail)` logs `detail` at construction | The detail never enters the value, so nothing downstream can leak it | It is logged even if a caller later handles the error; the one exception to "log at the boundary", and it should stay the only one |
| `bad_request(msg)` returns `Validation`, a 422 | Keeps handler-level checks in the shared taxonomy | The name says 400. In `routes/interviews.rs`, `turn` answers "interview is not active" with it, a 422, while the service reports the same state as `Conflict`, a 409 |
| 401 without a `WWW-Authenticate` header | A cookie session has no challenge to offer, and browsers would show a login prompt for `Basic` | RFC 9110 section 15.5.2 says a 401 MUST carry one. Common practice for cookie-based SPAs, but it is a deviation, and worth a comment in the code |
| `AppJson` shapes JSON rejections; `Path` and `Query` are axum's own | JSON bodies are where most bad input arrives | `GET /api/interviews/not-a-uuid` gets axum's plain-text 400 with no `code`, the bug the `AppJson` fix closed for bodies |

The second row is checkable. A `TraceLayer` built like the one in `app.rs`, in front of an `IntoResponse` that logs:

```text
ERROR request{method=GET uri=/boom}: ex: internal error error=pool timed out after 30s
 INFO request{method=GET uri=/boom}: tower_http::trace::on_response: finished processing request latency=0 ms status=500
ERROR request{method=GET uri=/boom}: tower_http::trace::on_failure: response failed classification=Status code: 500 Internal Server Error latency=0 ms
```

`TraceLayer::new_for_http` classifies 5xx responses as failures, and its `DefaultOnFailure` logs them at ERROR (tower-http 0.7.1). An alert on "ERROR lines per minute" counts each 500 twice, and only one of the two has the cause.

## The body: a stable code, a message, and nothing else

A client needs three things from an error: a status for generic machinery (retry libraries, proxies, dashboards), a **code** its own logic can branch on and that you promise never to rename, and a **message** a human can read, which you are free to reword. The `ErrorBody { code: &'static str, message: String }` struct is all of that; deriving `Serialize` on a struct instead of building `json!` literals per handler means the shape cannot drift.

What must never be in it: the `Display` of a database, I/O or HTTP-client error (hostnames, SQL, file paths, and URLs, query-string keys included), a `Debug` dump, a backtrace, a Rust type name, an upstream provider's body, and anything that answers a question the caller is not allowed to ask, such as whether an account exists. The rule that survives audits is "only strings we wrote reach the client": every message is a literal or a format of values the client already sent.

| Body format | Shape | Machine-readable field | Who uses it |
|---|---|---|---|
| RFC 9457 problem details | `application/problem+json`: `type`, `title`, `status`, `detail`, `instance`, plus extension members | `type`, a URI that is the problem's primary identifier | Standards-track since 2023 (it obsoletes RFC 7807); the `http-api-problem` crate implements the 7807 version, with an axum integration |
| This app | `{"code", "message"}` | `code` | The comment in `error.rs` calls it RFC 9457 "loosely": the same split of stable identifier and human text, without the media type |
| crates.io | `{"errors": [{"detail": "..."}]}` | none: the status is the only structured signal | `src/util/errors/json.rs` in the crates.io repository |
| axum's `error-handling` example | `{"message"}` | none | A teaching example |

RFC 9457 says three things worth taking even if you never send `problem+json`: the `status` member must match the real status; clients must ignore extension members they do not recognise (so you can add fields without breaking anyone); and section 5 asks generators to keep implementation details such as a stack dump out of the response. This course's position: a stable `code` is the requirement; the RFC's media type is worth adopting for a public API with third-party integrators, where a standard saves you documentation, and optional for a first-party SPA, where one fetch wrapper (`web/src/lib/api.ts` here) is the only reader.

## Status codes that carry a decision

The taxonomy itself is in the API design lesson. On the Rust side, the work is making each decision a property of the type rather than a choice made per handler.

| Pair | The rule | How the Rust side encodes it |
|---|---|---|
| 400 or 422 | 400 for a request that cannot be parsed; 422 (RFC 9110, 15.5.21) for well-formed content that cannot be processed | axum's `JsonRejection` already splits them: `JsonSyntaxError` is 400, `JsonDataError` is 422, `MissingJsonContentType` 415. Keep `rejection.status()` rather than flattening |
| 401 or 403 | 401: we do not know who you are. 403: we do, and no | A `CurrentUser` extractor whose rejection is `Unauthorized`; a `Forbidden` variant only services return |
| 404 or 403 for a resource you may not see | RFC 9110, 15.5.4: a server that wishes to hide a forbidden resource's existence MAY answer 404 | The service returns `NotFound` for both cases, so no handler can get it wrong. `InterviewService::get` does: `if i.user_id != user_id { return Err(AppError::NotFound("interview")); }` |
| 409 | The request conflicts with the resource's current state; the client can reconcile and resubmit | A variant per conflict the client can act on (`AlreadyShipped`); a unique-constraint violation translated in the service, as `InterviewService::start` does with `SqlErr::UniqueConstraintViolation` |
| 429 | You, specifically, are over a limit (RFC 6585); `Retry-After` MAY say how long | A field on the variant, `retry_after_secs: Option<u64>`, so the header cannot be forgotten by one handler |
| 503 or 500 | 503: a temporary overload, likely to pass after a delay (RFC 9110, 15.6.4). 500: a fault we do not expect to pass | Classified in the domain, where the pool timeout is known to be transient; not inferred from the status later |

## Log once, at the boundary, with the whole chain

A failure should produce one log line, written where the most is known: at the boundary, inside the request's span (method, route, request id, user), with the complete cause chain. Logging at every layer instead produces the opening program's output: several lines per failure, none of them complete, each counted by every alert.

There are two places to write that one line. This app writes it inside `into_response`, which works but is a side effect in a conversion. axum's `error-handling` example (its own documentation links it) puts the error into the response's extensions instead, logs it from a small middleware, and turns off `TraceLayer`'s failure logging with `on_failure(())` so the error is logged once. crates.io does the same at scale: an `ErrorField` extension carries the error's type and message, and its `log_request` middleware writes one line per request, at INFO, with `error.kind` and `error.message` as fields. The `log_failures` middleware above is that pattern:

```rust
/// `Display` of each error in the `source()` chain, outermost first.
pub fn chain(e: &(dyn Error + 'static)) -> String {
    std::iter::successors(Some(e), |&e| e.source())
        .map(|e| e.to_string())
        .collect::<Vec<_>>()
        .join(": ")
}

/// The one place a failed request is logged, with the whole chain.
async fn log_failures(req: Request, next: Next) -> Response {
    let (method, path) = (req.method().clone(), req.uri().path().to_owned());
    let res = next.run(req).await;
    if let Some(Report(e)) = res.extensions().get::<Report>() {
        tracing::error!(
            %method,
            path,
            status = res.status().as_u16(),
            error.chain = chain(e.as_ref()),
            "request failed"
        );
    }
    res
}
```

Walking `source()` yourself looks redundant, because `tracing` can record an error as an error: `error = &e as &dyn Error` calls the subscriber's `record_error`. Whether the chain survives then depends on the formatter. The same event under tracing-subscriber 0.3.23's two built-in formats:

```rust
fn log(e: &LoadError) {
    tracing::error!(error = e as &dyn Error, "request failed");
}
```

```text
ERROR request failed error=loading order 1 error.sources=[connection refused]
{"level":"ERROR","fields":{"message":"request failed","error":"loading order 1"}}
```

The compact formatter walks the chain; the JSON formatter, the one production log pipelines parse (this app included), records only the outermost `Display`. "Connection refused", the only useful part, is gone. An explicit `error.chain` field (or `{:#}` on an `anyhow::Error`, which joins the chain with `: `) does not depend on which formatter a deploy happens to use. One more detail: an error whose `Display` already includes its source *and* returns it from `source()` prints it twice in a walked chain. sea-orm's `DbErr::ConnectionAcquire` does (`"Failed to acquire connection from pool: {0}"` with `#[source]`); the [`thiserror` lesson](/learn/rust/errors-and-types/library-errors-with-thiserror) gives the rule: render a source or wrap it, not both.

What gets logged at all: 5xx responses at ERROR, because they are yours to fix. 4xx responses are the client's business: count them in metrics by route and code, and log them at DEBUG or not at all. A login endpoint that logs every wrong password at ERROR has an alert that fires on credential stuffing and on nothing else.

## The internal variant carries an opaque report

Every service has failures it will never handle individually: a query that should not fail, a file that should exist. They need one variant whose payload the boundary can log in full and never show. Three choices:

| Payload | Keeps the chain | Downcast later | Size of the variant's field (measured) | Risk |
|---|---|---|---|---|
| `String` (this app) | As text only | No | 24 bytes | Conversions that use `to_string()` instead of `{e:#}` silently drop sources |
| `Box<dyn Error + Send + Sync>` | Yes | Yes | 16 bytes | No context chain unless every layer wraps by hand |
| `anyhow::Error` (`#[source]`) | Yes, with `.context()` layers and an optional backtrace | Yes | 8 bytes | None beyond the general one below |

(Sizes from `std::mem::size_of` with rustc 1.98.1 and anyhow 1.0, on the course's Ryzen 9 9950X3D under WSL2; an enum with a `u64` variant and an `anyhow::Error` variant measured 16 bytes against 24 for the `String` version.)

`anyhow::Error` is the usual answer, for the reasons in the lesson on `anyhow`: one pointer, context layers, backtraces. The general risk is that its text is one `to_string()` away from a response. Two rules keep it out. Give the variant a fixed `#[error("internal error")]` and the report as `#[source]`, not `#[error(transparent)]`, which would make the variant's `Display` the cause's text and turn any `e.to_string()` into a leak. And write the internal arm of `into_response` as a literal, so no default arm ever formats it. With `#[from] anyhow::Error` (or the manual `From` above), any `?` on an `anyhow::Result` in a service becomes an internal error, which is exactly the meaning you want.

## Retryable or permanent is part of the contract

Whether repeating a request can help is a fact about the failure, and only the code that produced it knows. A pool timeout will probably pass; a declined card will not; an "already shipped" will not until the client re-reads the order. Encode it once, on the domain error, as `retry_after()` does above, and two different consumers read it.

The HTTP boundary turns it into a status and a header: `Some(wait)` becomes 503 (or 429 for a per-client limit) with `Retry-After` in whole seconds, at least 1; `None` keeps the 4xx or 500. Your own retry layers read the same method, which is the part teams forget: a job worker or an outbound client that retries "on error" retries declined cards three times.

```rust
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum PaymentError {
    #[error("card declined")]
    Declined,
    #[error("payment provider busy")]
    Busy { retry_after: Duration },
}

impl PaymentError {
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            PaymentError::Busy { retry_after } => Some(*retry_after),
            PaymentError::Declined => None,
        }
    }
}

/// Retries only what the error says can succeed later, and only so often.
async fn with_retries<T>(
    mut op: impl AsyncFnMut() -> Result<T, PaymentError>,
) -> Result<T, PaymentError> {
    let mut attempt = 1;
    loop {
        match op().await {
            Err(e) if attempt < 3 => match e.retry_after() {
                Some(wait) => {
                    println!("attempt {attempt}: {e}; retrying in {wait:?}");
                    tokio::time::sleep(wait).await;
                    attempt += 1;
                }
                None => return Err(e),
            },
            other => return other,
        }
    }
}

#[tokio::main]
async fn main() {
    let mut busy_twice = 0;
    let charged = with_retries(async || {
        busy_twice += 1;
        if busy_twice <= 2 {
            Err(PaymentError::Busy {
                retry_after: Duration::from_millis(10),
            })
        } else {
            Ok("charged")
        }
    })
    .await;
    println!("{charged:?}");
    let declined: Result<(), _> = with_retries(async || Err(PaymentError::Declined)).await;
    println!("{declined:?}");
}
```

```text
attempt 1: payment provider busy; retrying in 10ms
attempt 2: payment provider busy; retrying in 10ms
Ok("charged")
Err(Declined)
```

The match on `retry_after()` is exhaustive, so a new variant forces a decision about retrying, the same way it forces a status. (`AsyncFnMut` and `async ||` closures are stable since Rust 1.85.) A 500 is `None` here on purpose: if you knew the failure was transient you would have given it a transient variant. A client may still retry an idempotent request once; that is its decision, informed by your status, and never a reason for your own layers to hammer a dependency that is failing for a reason nobody understands yet.

## Extractor rejections bypass your error type

Extractors run before your handler. When one fails, its `Rejection` type, which implements `IntoResponse`, becomes the response, and the handler never runs. axum's `extract` documentation, "Customizing extractor responses": if an extractor fails it returns a response with the error and your handler is not called. So none of the mapping above sees a malformed body, path or query:

```text
POST /orders {"sku": "A-1" -> 400 Failed to parse the request body as JSON: EOF while parsing an object at line 1 column 13
POST /orders {"sku": "A-1", "quantity": -2} -> 422 Failed to deserialize the JSON body into the target type: quantity: invalid value: integer `-2`, expected u32 at line 1 column 29
POST /orders {"sku": "A-1", "quantity": 2} -> 415 Expected request with `Content-Type: application/json`
GET /orders?limit=ten  -> 400 Failed to deserialize query string: limit: invalid digit found in string
```

The statuses are good (axum 0.8.9 makes the 400, 415 and 422 distinctions for you); the bodies are `text/plain` with no code. The documentation and axum's `customize-extractor-error` example give the options:

- **Take `Result<Json<T>, JsonRejection>` as the argument** and convert with `?`, as `cancel` does with its path. Fine for one handler; noise in fifty.
- **A wrapper extractor whose `Rejection` is your error.** Write it once per extractor and use it everywhere:

```rust
/// `Json<T>`, but its rejection is an `ApiError`.
pub struct AppJson<T>(pub T);

impl<S, T> FromRequest<S> for AppJson<T>
where
    Json<T>: FromRequest<S, Rejection = JsonRejection>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let Json(value) = Json::<T>::from_request(req, state).await?;
        Ok(AppJson(value))
    }
}
```

```text
POST /orders {"sku": "A-1" -> 400 {"code":"bad_request","message":"Failed to parse the request body as JSON: EOF while parsing an object at line 1 column 13"}
POST /orders {"sku": "A-1", "quantity": -2} -> 422 {"code":"validation_error","message":"Failed to deserialize the JSON body into the target type: quantity: invalid value: integer `-2`, expected u32 at line 1 column 29"}
POST /orders {"sku": "A-1", "quantity": 2} -> 415 {"code":"unsupported_media_type","message":"Expected request with `Content-Type: application/json`"}
GET /orders?limit=ten  -> 400 {"code":"bad_request","message":"Failed to deserialize query string: limit: invalid digit found in string"}
```

- **The same wrapper, derived.** With axum's `macros` feature, `#[derive(FromRequest)]` and `#[from_request(via(axum::Json), rejection(JsonError))]` generate it; this app's `AppJson` in `crates/api/src/extractors.rs` is declared that way. `axum_extra::extract::WithRejection<Json<T>, ApiError>` does it without a new type, at the cost of a longer signature in every handler.

Keep the rejection's own `status()` when you convert. The first version of this app's `AppJson` turned every rejection into 422 and lost the line between a broken client serialiser (400) and a wrong field (422). Rejection messages are safe to return: they describe only what the client sent. Two more responses never reach a handler and need the same treatment: unknown routes (`Router::fallback`, which this app's `api_not_found` covers) and wrong methods (`Router::method_not_allowed_fallback`).

## `?` all the way down

With the types in place, a handler is its happy path. The `From` impls say which errors can arrive and how they convert, and lesson 1's rule applies at this layer too: implement `From` only when the conversion needs nothing from the call site.

That rule decides where library errors are translated. `impl From<sqlx::Error> for ApiError` lets a handler `?` a query directly, and maps `RowNotFound` the same way everywhere, usually to a 500, although for `GET /orders/7` it means 404. This app has the mild version, `From<sea_orm::DbErr> for ApiError`, which only ever builds `Database`; it is safe because sea-orm reports a missing row as `Ok(None)` from `.one()`, and services turn that into `NotFound` with `ok_or`. Translate a library's error in the service, where you know what the query was for, and let the HTTP layer convert only domain errors.

## What the community settled on, and where it still argues

Settled, in axum's documentation and examples and in large services: an application error enum (or a boxed trait object, as crates.io's `BoxedAppError`) implementing `IntoResponse`; `From` impls so handlers use `?`; fixed text for 500s with the cause logged; extractor rejections wrapped. Note that axum's `anyhow-error-response` example answers every error with `format!("Something went wrong: {}", self.0)`, the cause's text, as a 500. It shows the plumbing; copied into a service, it is the leak from the opening program.

Still argued:

- **Where to log.** Inside `into_response` (simple; this app) or from middleware reading response extensions (no side effects in a conversion, one line per request; axum's example, crates.io). This course recommends the middleware, and turning off `TraceLayer`'s duplicate.
- **RFC 9457 or your own shape.** Public platforms increasingly use `problem+json`; many Rust services, crates.io among them, have their own. Either is fine with a stable code; the shape without a code is not.
- **400 or 422 for domain validation.** RFC 9110 permits 422 for content that parses but cannot be processed; many APIs send 400 for all client input errors. Pick one, document it, test it.
- **One error type for the service or one per module.** One enum is easy to map exhaustively; per-module enums with `From` into an API error scale better past a few dozen variants. The boundary pattern is the same.

## When to break the rule

- **A protocol fixes the body.** An OAuth 2.0 token endpoint must answer errors as RFC 6749 section 5.2 says: 400 (unless specified otherwise) with an `error` member from a fixed list such as `invalid_grant`. Give that route its own response type instead of bending `ApiError`.
- **The response has already started.** A streaming response (SSE, a chunked download) sent its 200 before the failure. The error goes in band: this app's coach stream sends an `event: error`, and the client must handle it as well as statuses.
- **Webhooks you receive.** The sender reads only the status, usually "2xx or retry". A 500 there means "send it again", so a permanently bad payload should be acknowledged with a 2xx (or a 4xx the sender treats as final) and logged, or it will be redelivered for days.

## How it fails in production

**Symptom: production logs say `error: "loading order 1"` and nothing else, while local logs showed the cause.** Diagnosis: errors recorded as `&dyn Error` values, a JSON formatter in production that records only the outermost `Display` (tracing-subscriber 0.3.23), and a compact formatter locally that walks `source()`. Fix: record the chain explicitly (`error.chain`, or `{:#}` on `anyhow`) and test the production formatter's output once.

**Symptom: the on-call is paged twice for every 500, and the error-rate dashboard reads double the 5xx counter.** Diagnosis: the boundary logs the cause at ERROR and `TraceLayer`'s default `on_failure` logs "response failed" at ERROR for the same response. Fix: one of them, usually `on_failure(())` with the cause logged by your middleware; alert on the metrics counter, not on log lines.

**Symptom: an API key appears in a customer's bug report screenshot.** Diagnosis: someone added `Upstream(#[from] reqwest::Error)` to the domain enum with `#[error("upstream failed: {0}")]`, and the boundary's default arm returned its `Display`. reqwest's `Display` (0.13.5) ends with `for url (...)`, and the key was in the query string. Fix: no default arm that formats an error; upstream failures get a fixed public message, as `ai_upstream` enforces here; keys go in headers.

**Symptom: during a traffic spike, clients' retry storms keep the database pool saturated for minutes after the spike ends.** Diagnosis: pool exhaustion surfaced as a 500 with no `Retry-After`, so clients either gave up or retried immediately with no backoff. Fix: classify pool timeouts as transient in the domain, answer 503 with `Retry-After`, and have clients honour it with jitter; crates.io maps its pool error to a 503.

## What a reviewer flags

- **A status code chosen in a handler.** Return a domain error and let the one `IntoResponse` decide.
- **`e.to_string()` or `format!("{e}")` in a response body** for anything that is not your own message. Fixed text for 5xx; the cause goes to the log.
- **A `_ =>` arm in the error mapping.** It decides the status and the message of variants that do not exist yet.
- **`tracing::error!` followed by `return Err(e)`.** Log or propagate; the boundary logs.
- **`#[error(transparent)]` on the internal variant.** Its `Display` becomes the cause's.
- **`Path`, `Query` or `Json` used directly** in a service whose clients expect the JSON error shape.
- **`From<LibraryError> for ApiError`.** Translate in the service, where "no row" can mean 404.
- **A 503 or 429 without `Retry-After`** when the code knows the wait, or a 500 for a pool timeout.

## Exercises

```exercise
id: one-boundary-no-leaks
title: "Fix it: a 500 for everything, with the database's address in the body"
prompt: |
  This handler uses the error type from axum's `anyhow-error-response` example: every failure
  becomes a 500 whose plain-text body is the cause's `Display`. Replace it with an error type of
  your own whose `IntoResponse` impl is the only place statuses are chosen, so that:

  - a missing order is `404` with `{"code": "not_found", "message": "order 7 not found"}`;
  - a pool timeout is `503` with code `unavailable` and `Retry-After: 1`;
  - a failed query is `500` with exactly `{"code": "internal", "message": "internal error"}`;
  - a 5xx response carries an `ErrorReport` in its extensions with the store error's full text,
    for the logging middleware; a 4xx carries none;
  - `/orders/abc` gets a `400` in the same JSON shape, with code `bad_request`.

  Leave `StoreError`, `Store` and `ErrorReport` as they are. Done when the tests pass and clippy is
  quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;
    use std::sync::Arc;

    use axum::extract::{Path, State};
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use axum::{Json, Router};
    use serde::Serialize;

    #[derive(Clone, Debug, PartialEq, Serialize)]
    pub struct Order {
        pub id: u64,
        pub total_cents: u64,
    }

    /// The storage layer's error type. It belongs to another module: leave it as it is.
    #[derive(Clone, Debug, thiserror::Error)]
    pub enum StoreError {
        #[error("no row in orders for id {0}")]
        NoRow(u64),
        #[error("timed out after {waited_ms} ms waiting for a pooled connection")]
        PoolTimeout { waited_ms: u64 },
        #[error("query failed: {detail} (sql: {sql})")]
        Query { sql: String, detail: String },
    }

    /// An in-memory stand-in for the order store. When `failure` is set, every
    /// call returns it.
    pub struct Store {
        pub orders: HashMap<u64, Order>,
        pub failure: Option<StoreError>,
    }

    impl Store {
        pub fn find(&self, id: u64) -> Result<Order, StoreError> {
            if let Some(e) = &self.failure {
                return Err(e.clone());
            }
            self.orders.get(&id).cloned().ok_or(StoreError::NoRow(id))
        }
    }

    /// The service's logging middleware looks for this in a response's
    /// extensions and logs it once, inside the request's span. Only failures
    /// that are the server's fault belong in it, with everything an operator
    /// needs to find the cause.
    #[derive(Clone, Debug)]
    pub struct ErrorReport(pub String);

    /// Copied from axum's `anyhow-error-response` example.
    pub struct AppError(anyhow::Error);

    impl<E> From<E> for AppError
    where
        E: Into<anyhow::Error>,
    {
        fn from(err: E) -> Self {
            Self(err.into())
        }
    }

    impl IntoResponse for AppError {
        fn into_response(self) -> Response {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Something went wrong: {}", self.0),
            )
                .into_response()
        }
    }

    async fn get_order(
        State(store): State<Arc<Store>>,
        Path(id): Path<u64>,
    ) -> Result<Json<Order>, AppError> {
        Ok(Json(store.find(id)?))
    }

    pub fn app(store: Store) -> Router {
        Router::new()
            .route("/orders/{id}", get(get_order))
            .with_state(Arc::new(store))
    }
test_file:
  rust: |
    use std::collections::HashMap;

    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use exercise::*;
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    struct Reply {
        status: StatusCode,
        content_type: Option<String>,
        retry_after: Option<String>,
        report: Option<ErrorReport>,
        body: Value,
    }

    fn store(failure: Option<StoreError>) -> Store {
        let order = Order {
            id: 1,
            total_cents: 2500,
        };
        Store {
            orders: HashMap::from([(1, order)]),
            failure,
        }
    }

    async fn get(store: Store, uri: &str) -> Reply {
        let req = Request::get(uri).body(Body::empty()).unwrap();
        let res = app(store).oneshot(req).await.unwrap();
        let header = |name| {
            res.headers()
                .get(name)
                .map(|v| v.to_str().unwrap().to_string())
        };
        let content_type = header(header::CONTENT_TYPE);
        let retry_after = header(header::RETRY_AFTER);
        let status = res.status();
        let report = res.extensions().get::<ErrorReport>().cloned();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes).to_string();
        let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
        Reply {
            status,
            content_type,
            retry_after,
            report,
            body,
        }
    }

    fn query_failure() -> StoreError {
        StoreError::Query {
            sql: "SELECT id, total_cents FROM orders WHERE id = $1".into(),
            detail: "connection to 10.0.4.7:5432 refused (user orders_rw)".into(),
        }
    }

    #[tokio::test]
    async fn an_existing_order_is_returned_as_json() {
        let r = get(store(None), "/orders/1").await;
        assert_eq!(r.status, StatusCode::OK, "body: {}", r.body);
        assert_eq!(r.body, json!({"id": 1, "total_cents": 2500}));
    }

    #[tokio::test]
    async fn a_missing_order_is_a_404_with_code_not_found() {
        let r = get(store(None), "/orders/7").await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "body: {}", r.body);
        assert_eq!(
            r.body,
            json!({"code": "not_found", "message": "order 7 not found"})
        );
    }

    #[tokio::test]
    async fn a_failed_query_is_a_500_that_names_nothing_internal() {
        let r = get(store(Some(query_failure())), "/orders/1").await;
        assert_eq!(
            r.status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "body: {}",
            r.body
        );
        assert_eq!(
            r.body,
            json!({"code": "internal", "message": "internal error"}),
            "the client gets a fixed message; the cause goes to the log"
        );
    }

    #[tokio::test]
    async fn the_cause_of_a_500_is_kept_for_the_log() {
        let r = get(store(Some(query_failure())), "/orders/1").await;
        let report = r
            .report
            .expect("a 500 should carry an ErrorReport in its response extensions");
        assert!(
            report.0.contains("10.0.4.7") && report.0.contains("SELECT"),
            "the report should keep the store error's full text, got {:?}",
            report.0
        );
    }

    #[tokio::test]
    async fn a_pool_timeout_is_a_503_with_retry_after() {
        let busy = StoreError::PoolTimeout { waited_ms: 5000 };
        let r = get(store(Some(busy)), "/orders/1").await;
        assert_eq!(
            r.status,
            StatusCode::SERVICE_UNAVAILABLE,
            "body: {}",
            r.body
        );
        assert_eq!(r.body["code"], "unavailable", "body: {}", r.body);
        assert_eq!(r.retry_after.as_deref(), Some("1"));
    }

    #[tokio::test]
    async fn client_errors_are_not_reported_to_the_log() {
        let r = get(store(None), "/orders/7").await;
        assert!(
            r.report.is_none(),
            "a 404 is the client's business, not an operator's: {:?}",
            r.report
        );
    }

    #[tokio::test]
    async fn a_malformed_id_gets_the_same_json_error_shape() {
        let r = get(store(None), "/orders/abc").await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "body: {}", r.body);
        assert_eq!(r.content_type.as_deref(), Some("application/json"));
        assert_eq!(r.body["code"], "bad_request", "body: {}", r.body);
    }
hints:
  - "Make the error an enum with a variant for the store's errors and one for the path's rejection, with a `From` impl for each, so the handler keeps its `?`s."
  - "Take the path as `Result<Path<u64>, PathRejection>` (from `axum::extract::rejection`) and apply `?` to it: the rejection then goes through your `From` impl instead of becoming axum's plain-text response."
  - "Build the body from a `#[derive(Serialize)]` struct with `code` and `message`; `(status, Json(body)).into_response()` sets the content type. Then add the header with `res.headers_mut()` and the report with `res.extensions_mut()`."
time_limit_ms: 3000
```

```exercise
id: one-into-response
title: "Make it idiomatic: three handlers, one mapping"
prompt: |
  Every handler in this library service matches on `LibraryError` and builds its own status and
  `json!` body. The behaviour is right and every test passes; the reviewer asks for the shape this
  lesson builds instead:

  - an error type of your own with a `From<LibraryError>` impl and an `IntoResponse` impl, which is
    the only place a status is chosen, with an arm per `LibraryError` variant and no wildcard
    (clippy's `wildcard_enum_match_arm` and `match_wildcard_for_single_variants` are on);
  - error bodies built from one `#[derive(Serialize)]` struct, so no `json!`;
  - handlers that return `Result<Json<Book>, YourError>` and use `?`: no handler returning
    `Response` or `impl IntoResponse`, no `Result<_, Response>`, no `map_err`, and no
    `Err(LibraryError::…) =>` arm left in a handler.

  Leave `Book`, `LibraryError` and `Library` as they are. Done when the tests still pass, clippy is
  quiet with the two lints added, and none of the patterns above remains.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use axum::extract::{Path, State};
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde::Serialize;
    use serde_json::json;

    #[derive(Clone, Debug, Serialize)]
    pub struct Book {
        pub id: u64,
        pub title: String,
        pub on_loan_to: Option<u64>,
    }

    /// The library's domain error. It belongs to the domain: leave it as it is.
    #[derive(Debug, thiserror::Error)]
    pub enum LibraryError {
        #[error("book {0} not found")]
        BookNotFound(u64),
        #[error("member {0} not found")]
        MemberNotFound(u64),
        #[error("book {0} is already on loan")]
        AlreadyOnLoan(u64),
        #[error("book {0} is not on loan")]
        NotOnLoan(u64),
        #[error("loan ledger write failed: {0}")]
        Ledger(String),
    }

    /// The domain service. Leave it as it is.
    pub struct Library {
        books: Mutex<HashMap<u64, Book>>,
        members: Vec<u64>,
        ledger_error: Option<String>,
    }

    impl Library {
        pub fn new(books: Vec<Book>, members: Vec<u64>, ledger_error: Option<String>) -> Self {
            let books = books.into_iter().map(|b| (b.id, b)).collect();
            Library {
                books: Mutex::new(books),
                members,
                ledger_error,
            }
        }

        pub fn book(&self, id: u64) -> Result<Book, LibraryError> {
            let books = self
                .books
                .lock()
                .expect("no code panics while holding the lock");
            books
                .get(&id)
                .cloned()
                .ok_or(LibraryError::BookNotFound(id))
        }

        pub fn lend(&self, id: u64, member: u64) -> Result<Book, LibraryError> {
            let mut books = self
                .books
                .lock()
                .expect("no code panics while holding the lock");
            let book = books.get_mut(&id).ok_or(LibraryError::BookNotFound(id))?;
            if !self.members.contains(&member) {
                return Err(LibraryError::MemberNotFound(member));
            }
            if book.on_loan_to.is_some() {
                return Err(LibraryError::AlreadyOnLoan(id));
            }
            if let Some(detail) = &self.ledger_error {
                return Err(LibraryError::Ledger(detail.clone()));
            }
            book.on_loan_to = Some(member);
            Ok(book.clone())
        }

        pub fn give_back(&self, id: u64) -> Result<Book, LibraryError> {
            let mut books = self
                .books
                .lock()
                .expect("no code panics while holding the lock");
            let book = books.get_mut(&id).ok_or(LibraryError::BookNotFound(id))?;
            if book.on_loan_to.is_none() {
                return Err(LibraryError::NotOnLoan(id));
            }
            if let Some(detail) = &self.ledger_error {
                return Err(LibraryError::Ledger(detail.clone()));
            }
            book.on_loan_to = None;
            Ok(book.clone())
        }
    }

    async fn get_book(State(lib): State<Arc<Library>>, Path(id): Path<u64>) -> Response {
        match lib.book(id) {
            Ok(book) => (StatusCode::OK, Json(book)).into_response(),
            Err(LibraryError::BookNotFound(id)) => (
                StatusCode::NOT_FOUND,
                Json(json!({"code": "not_found", "message": format!("book {id} not found")})),
            )
                .into_response(),
            Err(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"code": "internal", "message": "internal error"})),
            )
                .into_response(),
        }
    }

    async fn lend(State(lib): State<Arc<Library>>, Path((id, member)): Path<(u64, u64)>) -> Response {
        match lib.lend(id, member) {
            Ok(book) => (StatusCode::OK, Json(book)).into_response(),
            Err(LibraryError::BookNotFound(id)) => (
                StatusCode::NOT_FOUND,
                Json(json!({"code": "not_found", "message": format!("book {id} not found")})),
            )
                .into_response(),
            Err(LibraryError::MemberNotFound(m)) => (
                StatusCode::NOT_FOUND,
                Json(json!({"code": "not_found", "message": format!("member {m} not found")})),
            )
                .into_response(),
            Err(LibraryError::AlreadyOnLoan(id)) => (
                StatusCode::CONFLICT,
                Json(json!({"code": "already_on_loan", "message": format!("book {id} is already on loan")})),
            )
                .into_response(),
            Err(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"code": "internal", "message": "internal error"})),
            )
                .into_response(),
        }
    }

    async fn give_back(State(lib): State<Arc<Library>>, Path(id): Path<u64>) -> Response {
        match lib.give_back(id) {
            Ok(book) => (StatusCode::OK, Json(book)).into_response(),
            Err(LibraryError::BookNotFound(id)) => (
                StatusCode::NOT_FOUND,
                Json(json!({"code": "not_found", "message": format!("book {id} not found")})),
            )
                .into_response(),
            Err(LibraryError::NotOnLoan(id)) => (
                StatusCode::CONFLICT,
                Json(json!({"code": "not_on_loan", "message": format!("book {id} is not on loan")})),
            )
                .into_response(),
            Err(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"code": "internal", "message": "internal error"})),
            )
                .into_response(),
        }
    }

    pub fn app(lib: Library) -> Router {
        Router::new()
            .route("/books/{id}", get(get_book))
            .route("/books/{id}/lend/{member}", post(lend))
            .route("/books/{id}/return", post(give_back))
            .with_state(Arc::new(lib))
    }
test_file:
  rust: |
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use exercise::*;
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    fn library(ledger_error: Option<&str>) -> Library {
        let books = vec![
            Book {
                id: 1,
                title: "Dune".into(),
                on_loan_to: None,
            },
            Book {
                id: 2,
                title: "Emma".into(),
                on_loan_to: Some(10),
            },
        ];
        Library::new(books, vec![10, 11], ledger_error.map(String::from))
    }

    async fn call(lib: Library, method: &str, uri: &str) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        let res = app(lib).oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes).to_string();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    #[tokio::test]
    async fn a_book_is_returned_as_json() {
        let (status, body) = call(library(None), "GET", "/books/1").await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert_eq!(body, json!({"id": 1, "title": "Dune", "on_loan_to": null}));
    }

    #[tokio::test]
    async fn a_missing_book_is_a_404() {
        let (status, body) = call(library(None), "GET", "/books/9").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "body: {body}");
        assert_eq!(
            body,
            json!({"code": "not_found", "message": "book 9 not found"})
        );
    }

    #[tokio::test]
    async fn lending_to_an_unknown_member_is_a_404() {
        let (status, body) = call(library(None), "POST", "/books/1/lend/99").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "body: {body}");
        assert_eq!(
            body,
            json!({"code": "not_found", "message": "member 99 not found"})
        );
    }

    #[tokio::test]
    async fn lending_a_book_on_loan_is_a_409() {
        let (status, body) = call(library(None), "POST", "/books/2/lend/11").await;
        assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
        assert_eq!(
            body,
            json!({"code": "already_on_loan", "message": "book 2 is already on loan"})
        );
    }

    #[tokio::test]
    async fn returning_a_book_not_on_loan_is_a_409() {
        let (status, body) = call(library(None), "POST", "/books/1/return").await;
        assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
        assert_eq!(
            body,
            json!({"code": "not_on_loan", "message": "book 1 is not on loan"})
        );
    }

    #[tokio::test]
    async fn lending_and_returning_succeed() {
        let lib = library(None);
        let app = app(lib);
        let send = |uri: &str| {
            let req = Request::post(uri).body(Body::empty()).unwrap();
            app.clone().oneshot(req)
        };
        let lent = send("/books/1/lend/11").await.unwrap();
        assert_eq!(lent.status(), StatusCode::OK);
        let back = send("/books/1/return").await.unwrap();
        assert_eq!(back.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn a_ledger_failure_is_a_500_that_names_nothing_internal() {
        for uri in ["/books/1/lend/11", "/books/2/return"] {
            let lib = library(Some("disk full on ledger-2 (/var/lib/ledger)"));
            let (status, body) = call(lib, "POST", uri).await;
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{uri}: {body}");
            assert_eq!(
                body,
                json!({"code": "internal", "message": "internal error"}),
                "{uri}: the ledger's detail belongs in the log, not the response"
            );
        }
    }
lints: [clippy::wildcard_enum_match_arm, clippy::match_wildcard_for_single_variants]
forbid:
  - pattern: '\bjson!'
    message: "Build error bodies from one `#[derive(Serialize)]` struct instead of a `json!` literal at each site."
  - pattern: 'async\s+fn\s+\w+\s*\([^{]*\)\s*->\s*(?:Response|impl\s+IntoResponse)\b'
    message: "A handler should return `Result<Json<Book>, YourError>`; the error type's `IntoResponse` impl builds the error response."
  - pattern: 'Result<[^{;]*,\s*Response\s*>'
    message: "Use your own error type as the handler's error, not `Response`, so `?` can convert into it."
  - pattern: '\.map_err\s*\('
    message: "Let `?` convert `LibraryError` through a `From` impl; no `map_err` is needed."
  - pattern: 'Err\s*\(\s*LibraryError::[^=;]*\)\s*=>'
    message: "Handlers should not decide what each `LibraryError` means over HTTP; that belongs in one `IntoResponse` impl."
hints:
  - "A newtype is enough: `pub struct ApiError(LibraryError);` with `impl From<LibraryError> for ApiError`. A tuple like `(StatusCode, Json<…>)` cannot be the target of your `From` impl: both types are foreign (the orphan rule)."
  - "In `into_response`, match on the inner error to get `(status, code)`; two variants can share an arm with `|`. For a 5xx, the message is a fixed string; otherwise it is the error's `Display`."
  - "Each handler becomes one line: `Ok(Json(lib.book(id)?))`."
time_limit_ms: 3000
```

## Senior signals

- You put the mapping from domain errors to HTTP in exactly one `IntoResponse` impl, exhaustive with no wildcard, and keep HTTP types out of the domain crate by its dependency list, not by convention.
- You can say what axum does with a handler's `Err`: services are infallible, `Result<T, E>` is a response when `E` is, and an extractor's rejection is answered before your handler runs.
- You give clients a stable code and a message you wrote, and you can name what never goes in a body: library `Display`s, URLs, SQL, upstream bodies, existence of things they may not see.
- You log each failure once, at the boundary, inside the request span, with the cause chain as an explicit field, and you know which formatter drops `source()`.
- You make retryability a method on the domain error, read by both the HTTP boundary (503 or 429 with `Retry-After`) and your own retry loops.
- You wrap `Json`, `Path` and `Query` once so their rejections share your shape and keep axum's 400/415/422 distinctions.
- You translate library errors in the service, where "no row" can become 404, and keep `From` impls at the edge for domain errors only.

## Check yourself

```quiz
- q: |-
    A request hits this route with a body that is not JSON. What does the client receive?

    ```rust
    async fn create(Json(input): Json<NewOrder>) -> Result<Json<Order>, ApiError> {
        let order = orders::create(input)?;
        Ok(Json(order))
    }
    ```

    `ApiError`'s `IntoResponse` answers every error with a JSON body `{"code", "message"}`.
  options: ["A 500 from `ApiError`, since the body error has no `From` impl to use", "A 400 from `ApiError` with code `bad_request`, since `?` converts the failure", "Axum's plain-text 400, because the extractor fails before the handler runs", "A 422 with an empty body, which is axum's default for any extractor failure"]
  answer: 2
  explanation: >-
    Extractors run before the handler, and a failed extractor's Rejection is itself the response, so ApiError never sees it. axum returns 400 with a text/plain message for unparseable JSON (422 is for well-formed JSON of the wrong shape). Wrapping Json in an extractor whose Rejection is ApiError, or taking Result<Json<T>, JsonRejection>, brings it into the shape.
- q: |-
    Reviewing an error enum for a service, which line do you ask to change?

    ```rust
    #[derive(Debug, thiserror::Error)]
    pub enum ApiError {
        #[error("order {0} not found")]
        NotFound(u64),
        #[error("order {0} has already shipped")]
        AlreadyShipped(u64),
        #[error(transparent)]
        Internal(#[from] anyhow::Error),
    }
    // in into_response: other => (status, Json(body(other.to_string())))
    ```
  options: ["`NotFound(u64)`, which should hold the whole order rather than its id", "`#[derive(Debug)]`, which should be removed so the error cannot be logged", "`#[from] anyhow::Error`, since `From` impls on error types are never allowed", "`#[error(transparent)]`, which makes the 500's message the cause's text"]
  answer: 3
  explanation: >-
    transparent forwards Display (and source) to the anyhow error, so the default arm's to_string() puts the database or upstream text in the response. A fixed #[error("internal error")] with the report as #[source], and a literal message in the internal arm, keep it out. A From<anyhow::Error> impl is the usual way to make service failures internal; an id is the right payload for a not-found; Debug is what the log needs.
- q: >-
    A service logs errors with tracing::error!(error = &e as &dyn Error, "request failed") and uses tracing-subscriber's JSON formatter in production. The error's source() chain has three levels. What does the log line contain?
  options: ["All three messages, joined with a colon, in the `error` field", "The error's Debug representation, with every source nested", "The outermost message only, in the `error` field", "All three, as an `error.sources` list beside the `error` field"]
  answer: 2
  explanation: >-
    In tracing-subscriber 0.3.23 the compact and full formatters implement record_error and print error.sources=[...], but the JSON formatter falls back to the default, which records the Display of the outermost error only. Recording the chain explicitly as a field, or formatting an anyhow::Error with {:#}, does not depend on the formatter.
- q: >-
    A pool of database connections is exhausted, and acquiring one times out after 30 seconds. Which response does the boundary send, and what does it tell callers?
  options: ["504, since the database is an upstream that timed out on the server", "429 with Retry-After, saying this client has sent too many requests", "500, since a failure inside the server is always an internal error", "503 with Retry-After, saying the same request should work after a wait"]
  answer: 3
  explanation: >-
    RFC 9110 defines 503 as a temporary overload likely to be alleviated after some delay, and it may carry Retry-After. That tells retry libraries to back off rather than give up or retry at once. 429 blames one client for a server-wide condition; 504 is for a gateway waiting on an upstream server, not for a local pool; a 500 says nothing about whether waiting helps.
- q: |-
    Which version of this handler would a reviewer approve?

    ```rust
    // A
    async fn get_book_a(Path(id): Path<u64>) -> Response {
        match library().book(id) {
            Ok(b) => Json(b).into_response(),
            Err(LibraryError::NotFound(_)) => StatusCode::NOT_FOUND.into_response(),
            Err(e) => {
                tracing::error!("{e}");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }
    // B
    async fn get_book_b(Path(id): Path<u64>) -> Result<Json<Book>, ApiError> {
        Ok(Json(library().book(id)?))
    }
    ```
  options: ["A, because each status is visible where the handler can be read", "B, as long as `ApiError` maps every variant in one `IntoResponse` impl", "B, but only if `ApiError` also implements `Serialize` for its body", "A, because B cannot log the cause of a 500 without a second handler"]
  answer: 1
  explanation: >-
    B keeps the handler to its happy path and puts the status decision in one exhaustive place, so the same failure cannot map differently in two handlers and the cause is logged once at the boundary. A repeats the mapping in every handler and logs without request context. Logging does not need a second handler; serialising the error type itself would invite leaking its fields, so the body is a separate struct.
```
