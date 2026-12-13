---
slug: observability-with-tracing
title: "Observability with tracing: spans, structured fields, OpenTelemetry and reporting errors once"
description: Instrument an async Rust service the way production teams do with tracing, with spans that follow futures across await points, typed fields instead of interpolated strings, an #[instrument] policy that cannot leak secrets, one error report with its whole chain, OpenTelemetry traces that cross services, and metrics with bounded labels, measured and read against this app's telemetry.rs.
minutes: 55
difficulty: medium
tags: [rust, tracing, observability, opentelemetry, metrics, logging, async, languages]
---
A Python service logs with the standard library's `logging` and f-strings, and catches and logs at whatever layer the exception passes through:

```python
logger = logging.getLogger(__name__)

def charge(user_id, card, cents):
    logger.info(f"charging user {user_id} {cents} cents")
    ...

def checkout(order_id, user_id, card):
    try:
        charge(user_id, card, 2500)
    except GatewayError as e:
        logger.error(f"charge failed for order {order_id}: {e}")
        raise
```

The first month of Rust keeps that shape and adds the two things everyone copies from the `tracing` README, a span and `#[instrument]`:

```rust
#[derive(Debug)]
pub struct Card {
    pub number: String,
    pub cvc: String,
}

#[tracing::instrument(err)]
async fn charge(user_id: u64, card: Card, cents: u64) -> Result<(), String> {
    tracing::info!("charging user {} {} cents", user_id, cents);
    tokio::time::sleep(Duration::from_millis(10)).await;
    Err("payment gateway timed out".to_string())
}

async fn checkout(order_id: u64, user_id: u64) {
    let span = tracing::info_span!("checkout", order_id);
    let _guard = span.enter();
    let card = Card {
        number: "4242424242424242".to_string(),
        cvc: "123".to_string(),
    };
    if let Err(e) = charge(user_id, card, 2500).await {
        tracing::error!("charge failed for order {}: {}", order_id, e);
    }
}
```

Two checkouts run concurrently on one runtime thread (the whole program is in `solutions/examples`). The output, with `tracing-subscriber`'s default text format:

```text
 INFO checkout{order_id=1001}:charge{user_id=77 card=Card { number: "4242424242424242", cvc: "123" } cents=2500}: charging user 77 2500 cents
 INFO checkout{order_id=1001}:checkout{order_id=1002}:charge{user_id=78 card=Card { number: "4242424242424242", cvc: "123" } cents=2500}: charging user 78 2500 cents
ERROR checkout{order_id=1001}:charge{user_id=77 card=Card { number: "4242424242424242", cvc: "123" } cents=2500}: error=payment gateway timed out
ERROR checkout{order_id=1001}:checkout{order_id=1002}: charge failed for order 1001: payment gateway timed out
ERROR checkout{order_id=1001}:checkout{order_id=1002}:charge{user_id=78 card=Card { number: "4242424242424242", cvc: "123" } cents=2500}: error=payment gateway timed out
ERROR checkout{order_id=1001}:checkout{order_id=1002}: charge failed for order 1002: payment gateway timed out
```

A reviewer leaves four comments.

1. **The card number and CVC are in every line.** `#[instrument]` records every argument, and `Card` derives `Debug`. The log store is now in scope for PCI DSS.
2. **The spans are wrong.** Order 1002's lines sit *inside* order 1001's span, and "charge failed for order 1001" is attributed to checkout 1002. `span.enter()` was held across an `.await`, so when the first task yielded, the second ran inside a span it never entered. Every trace built from this output is fiction.
3. **One failure, two ERROR lines.** `#[instrument(err)]` logged it in `charge`; `checkout` logged it again. An alert that counts ERROR lines counts each failure twice, and only one of the two says which order.
4. **The values are in the message.** "How many charges failed for user 77 today?" needs a regular expression against prose, and it breaks the day someone rewords the message.

The rest of this lesson is the model that fixes all four, then the pieces a production service adds: a span per request with a request id, the subscriber and its cost, OpenTelemetry across services, metrics, panics. The language-neutral half (what each signal is for, percentiles from buckets, sampling arithmetic, `traceparent` decoded) is in [observability in code](/learn/senior-craft/software-craft/observability-in-code); this lesson is the Rust mechanism.

## The model: events, spans, fields, subscribers

The `tracing` crate's documentation (0.1.44) separates two things Python's `logging` merges. An **event** is "something that happened": one point in time, with a level, a message and fields. A **span** is "a period of time with a beginning and an end", with its own fields, and spans nest. A **subscriber** is notified when an event happens and when a span is entered or exited; it decides what to keep and how to write it. Your code only emits; the binary installs one subscriber at start-up.

The reviewed version of the same program:

```rust
pub struct Card {
    pub number: String,
    pub cvc: String,
}

#[instrument(skip(card))]
async fn charge(user_id: u64, card: Card, cents: u64) -> Result<(), String> {
    tracing::info!("charging card");
    tokio::time::sleep(Duration::from_millis(10)).await;
    Err("payment gateway timed out".to_string())
}

async fn checkout(order_id: u64, user_id: u64) {
    let card = Card {
        number: "4242424242424242".to_string(),
        cvc: "123".to_string(),
    };
    async {
        if let Err(e) = charge(user_id, card, 2500).await {
            tracing::error!(error = %e, "charge failed");
        }
    }
    .instrument(info_span!("checkout", order_id))
    .await
}
```

```text
 INFO checkout{order_id=1001}:charge{user_id=77 cents=2500}: charging card
 INFO checkout{order_id=1002}:charge{user_id=78 cents=2500}: charging card
ERROR checkout{order_id=1001}: charge failed error=payment gateway timed out
ERROR checkout{order_id=1002}: charge failed error=payment gateway timed out
```

Each line now carries exactly its own context, the card is gone, and the failure is reported once. The sections below take the mechanisms one at a time.

### Fields, and the `%` and `?` sigils

`tracing::error!(error = %e, "charge failed")` records a field named `error` and a constant message. The `%` sigil records the value with its `Display` implementation, `?` with `Debug`; integers, booleans and strings are recorded as typed values without either. Dotted names (`error.chain`, `user.id`) are allowed, and `tracing::field::Empty` declares a span field to be filled in later with `span.record(…)`.

Field names are an API. Once a dashboard filters on `order_id` and an alert counts events where `error` is present, renaming the field breaks them as surely as renaming a JSON key breaks a client, and no compiler will tell you. Pick names once per service (OpenTelemetry's semantic conventions, such as `http.request.method` and `http.route`, are a ready-made list, and this app's metrics use them), keep the message a constant that names the event, and put every value in a field. The message then works as an event name you can count.

Fields also cost nothing until a subscriber wants them. The macros evaluate field expressions only after the level and the filter have said yes: `debug!(dump = %expensive())` under an `info` filter did not call `expensive()` at all when tried here, and called it once when the same line was `info!`.

### Spans across `.await`: `instrument`, never `enter`

`Span::enter` returns a guard; while it lives, the span is the current span *of this thread*. In async code a task yields at `.await` and the runtime polls another task on the same thread, with the guard still alive. The `Span::enter` documentation has a warning about exactly this ("In Asynchronous Code"): holding the guard across an `.await` produces incorrect traces, because another task begins executing inside the entered span. The opening output is that bug.

The fix is to attach the span to the future rather than to the thread. `.instrument(span)`, from the `Instrument` trait, enters the span every time the future is polled and exits it every time the future yields, so the span follows the task wherever it runs. `#[instrument]` on an `async fn` does the same, and `Span::in_scope(|| …)` is the right tool for a synchronous section inside async code. Work handed to `tokio::spawn` does not inherit the caller's span at all: pass it with `.instrument(Span::current())`, as this app's coach handler does for the background task that persists a streamed reply (its comment: the spawned task outlives the request, and `.instrument` carries the request span into its logs).

No default lint catches a held guard (clippy 0.1.98 with `pedantic` and `nursery` enabled was silent on the opening program). Clippy can be taught to: its `await_holding_invalid_type` lint reads a list of types from `clippy.toml`, and with

```toml
await-holding-invalid-types = [
  { path = "tracing::span::Entered", reason = "use .instrument(span) in async code" },
]
```

it reported `holding a disallowed type across an await point` on the `let _guard = span.enter();` line. A team with async code should have that line in its `clippy.toml`.

### `#[instrument]`: what it records unless told otherwise

The attribute's documentation is explicit: by default all arguments become fields on the span, recorded with `fmt::Debug` when they do not implement `tracing::Value`, at level INFO. That default is the leak:

```rust
#[instrument]
async fn login(email: &str, password: &str, remember_me: bool) -> Result<u64, String> {
    tracing::info!("checking credentials");
    verify(email, password)
}

#[instrument(skip(email, password), fields(user_id = tracing::field::Empty), err)]
async fn login_reviewed(email: &str, password: &str, remember_me: bool) -> Result<u64, String> {
    let user_id = verify(email, password)?;
    tracing::Span::current().record("user_id", user_id);
    tracing::info!("signed in");
    Ok(user_id)
}
```

```text
 INFO login{email="ada@example.com" password="correct horse battery" remember_me=true}: checking credentials
 INFO login_reviewed{remember_me=true user_id=7}: signed in
ERROR login_reviewed{remember_me=false}: error=wrong password
```

The options, from the attribute's documentation:

| Option | Effect | Use it for |
|---|---|---|
| `skip(a, b)` | Leaves those arguments out (they need not implement `Debug`) | Secrets, personal data, large values, `self` |
| `skip_all` | Leaves every argument out | The safe default for anything that takes a request, a config or a connection |
| `fields(k = expr, k = Empty)` | Adds fields; `Empty` reserves one to `record` later | Identifiers derived inside the function (`user_id` after the lookup) |
| `err` / `err(Debug)` | Emits an ERROR event when the function returns `Err`, with `Display` (or `Debug`) | The one function that is the reporting boundary, if any; below |
| `ret` | Emits an event with the return value (only on `Ok` for a `Result`) | Debugging pure functions; rarely in services |
| `level = "debug"`, `name`, `target` | Changes the span's level, name or target | Hot paths whose spans should vanish under an `info` filter |

The cost side of the default is real too: every `Debug` field is formatted on every call for every enabled span, and a `Vec` of ten thousand rows formats ten thousand rows. The policy this course recommends is `skip_all` plus explicit `fields(...)` on anything that crosses a trust boundary, so that a new argument added next year is not recorded until someone decides it should be.

## Report an error once, at the boundary, with its chain

`#[instrument(err)]` looks like free error logging. Put it on every layer, as code that has just discovered it often does, and each layer reports the same failure:

```rust
#[instrument(err)]
async fn fetch_row(id: u64) -> Result<String, StoreError> {
    Err(StoreError)
}

#[instrument(err)]
async fn load_order(id: u64) -> Result<String, OrderError> {
    fetch_row(id)
        .await
        .map_err(|source| OrderError { id, source })
}

#[instrument(err)]
async fn get_order(id: u64) -> Result<String, OrderError> {
    load_order(id).await
}
```

```text
ERROR get_order{id=7}:load_order{id=7}:fetch_row{id=7}: error=connection refused
ERROR get_order{id=7}:load_order{id=7}: error=loading order 7
ERROR get_order{id=7}: error=loading order 7
```

Three lines, and the one with the most context (the outermost) has the least information, because `err` records the error's `Display`, which for a well-formed error is its own message without its sources. The [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary) lesson measured the same problem in this app, where every 500 was logged twice (once by `AppError`'s `into_response`, once by `TraceLayer`'s default `on_failure`). The corrected shape: inner layers add context to the error and propagate it; exactly one place, the boundary, reports it, inside the request's span, with the whole `source()` chain as one field:

```rust
/// `Display` of each error in the `source()` chain, outermost first.
fn chain(e: &(dyn Error + 'static)) -> String {
    std::iter::successors(Some(e), |&e| e.source())
        .map(|e| e.to_string())
        .collect::<Vec<_>>()
        .join(": ")
}

#[instrument]
async fn get_order_reviewed(id: u64) -> Option<String> {
    match load_order_quiet(id).await {
        Ok(order) => Some(order),
        Err(e) => {
            tracing::error!(error.chain = chain(&e), "request failed");
            None
        }
    }
}
```

```text
ERROR get_order_reviewed{id=7}: request failed error.chain="loading order 7: connection refused"
```

Why an explicit `error.chain` field rather than recording the error as an error value: the errors-at-the-boundary lesson showed that tracing-subscriber's text formats walk `source()` but its JSON format, the one production pipelines parse, records only the outermost message. A string field you built does not depend on which formatter a deploy happens to use. In an axum service the boundary is a middleware that reads the error from the response's extensions, and `TraceLayer` is told not to log failures itself (`on_failure(())`); that lesson builds it.

## A span per request, with a request id

Every event a request causes should carry the request's identity, without each `info!` call passing it. In axum that is a span opened by middleware around the whole request; tower-http's `TraceLayer` does it, and [axum and tower](/learn/rust/services-in-rust/axum-and-tower) covers how layers wrap one another. This app's stack, from `app.rs`:

```rust repo:crates/api/src/app.rs
.layer(
    TraceLayer::new_for_http()
        .make_span_with(|req: &Request<Body>| {
            let request_id = req.headers().get("x-request-id").and_then(|v| v.to_str().ok()).unwrap_or("-");
            tracing::info_span!("request", method = %req.method(), uri = %req.uri().path(), request_id)
        })
        .on_response(DefaultOnResponse::new().level(Level::INFO)),
)
.layer(PropagateRequestIdLayer::x_request_id())
.layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
```

Read it bottom up, since the last layer added is the outermost: `SetRequestIdLayer` puts a UUID in `x-request-id` if the request has none, `PropagateRequestIdLayer` copies it onto the response so a user can quote it in a bug report, and `TraceLayer` opens the `request` span with the id as a field. Outside all three, `middleware::request_id::sanitise` deletes any client-supplied id that is not a well-formed UUID, so an attacker cannot put arbitrary text into every log line of their request or reuse an id to correlate with someone else's. The span records `uri.path()`, not the full URI, which keeps query strings (where tokens sometimes travel) out of the logs.

The same layers in a small program, with this app's production JSON format:

```text
{"level":"INFO","message":"order loaded","order_id":7,"target":"request_span","span":{"method":"GET","request_id":"2ac0102d-fee5-4aa8-8c02-be91c33d0758","uri":"/orders/7","name":"request"}}
x-request-id: "2ac0102d-fee5-4aa8-8c02-be91c33d0758"
```

The handler wrote `tracing::info!(order_id = id, "order loaded")` and nothing else; the request's identity came from the span.

**Outbound calls get child spans.** When the request calls another service, the call deserves its own span, so a trace shows how long the call took and how many attempts it made. This app's `RemoteGrader::send`, which tries the grading service up to twice, adds the trace headers but opens no span of its own: in a trace, both attempts' `grade` spans hang directly under `request`, and the time a failed first attempt spent connecting is not attributed to anything. An `info_span!("grader.request", attempt, http.response.status_code = tracing::field::Empty)` around each attempt, with the headers injected from inside it, is the push a reviewer would make.

## The subscriber: JSON in production, filtered by target

This app builds its subscriber once, in `telemetry::init`:

```rust repo:crates/api/src/telemetry.rs
let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
    // `sea_orm=warn` would also silence `sea_orm_migration` (targets match
    // by prefix), hiding which migrations ran at boot; re-enable it.
    EnvFilter::new(
        "info,ascend_api=debug,ascend_core=debug,tower_http=info,sea_orm=warn,sea_orm_migration=info,sqlx=warn",
    )
});
let logs = if json {
    fmt::layer().json().with_current_span(true).with_span_list(false).flatten_event(true).boxed()
} else {
    fmt::layer().compact().boxed()
};
```

Three ideas are packed in.

- **`RUST_LOG` wins.** `EnvFilter::try_from_default_env` reads it, so an operator can turn on `ascend_core::services::grading=trace` for one deploy without a code change. The fallback is a list of `target=level` directives; a target is the module path by default, and a directive applies to every target that starts with it, which is the trap the comment records.
- **JSON in production, text in development.** The JSON layer puts the event's fields at the top level (`flatten_event`) and the current span's fields under `span` (`with_current_span`), so the log explorer can filter on `request_id` or `order_id` without parsing anything.
- **Layers compose on a registry.** tracing-subscriber's `layer` module describes the model: a `Registry` at the root tracks spans, and each `Layer` added with `.with(…)` observes the same events; a filter can apply to the whole stack or, with `Layer::with_filter`, to one layer only. This app adds a second layer that turns spans into OpenTelemetry spans, with its own filter (next section). A custom `Layer` is also how you test instrumentation: one that pushes every event's fields into a `Vec` is a dozen lines, installed for a single test with `tracing::subscriber::with_default`.

### What it costs

Measured on this machine (rustc 1.98.1, release build, tracing 0.1.44 and tracing-subscriber 0.3.23, Ryzen 9 9950X3D under WSL2), writing to `io::sink` so that only formatting is measured, best of three rounds of a million calls, with a counting global allocator:

| Call | Time per call | Allocations per call |
|---|---|---|
| `debug!(order_id, user_id, …)` under an `info` filter | 0.2 ns | 0 |
| `info!` with the same call and no subscriber installed | 0.3 ns | 0 |
| `info!` with two fields, JSON line | 476 to 529 ns | 3 |
| `info!` with the values interpolated into the message, JSON line | 435 to 449 ns | 3 |
| `info!` with two fields, JSON line, inside a span with two fields | 1,277 to 1,339 ns | 13 |
| `info!` with two fields, compact text line | 435 to 503 ns | 0 |

Two readings. A disabled event is a cached check of the call site's interest, so leave `debug!` lines in hot code freely; the fields are not even evaluated. An enabled JSON line costs about half a microsecond, and over a microsecond with span context and 13 allocations, which is noise for a request that does any I/O and real money for a loop that logs per item: a service handling 10,000 requests a second that logs 20 lines each spends about a quarter of a core formatting JSON. Structured fields cost no more than interpolation here; the argument for them is queryability, not speed. The writer is the other cost: `fmt` writes to stdout synchronously, inside the request. `tracing-appender`'s non-blocking writer moves the write to a dedicated thread, keeps a `WorkerGuard` that flushes on drop (bind it to a named variable in `main`, not `_`), and by default drops lines when its queue is full; that trade is right for a firehose and wrong for audit logs.

## OpenTelemetry: traces that cross services

`tracing` spans live inside one process. OpenTelemetry (OTel) is the vendor-neutral standard for exporting them, with the same span tree, to a trace store such as Jaeger, and for continuing a trace in the next service. `tracing-opentelemetry` is the bridge: a `Layer` that creates an OTel span for each `tracing` span it is allowed to see and exports them through the OTel SDK, here over OTLP/HTTP. This app's version keeps that bridge narrow:

```rust repo:crates/api/src/telemetry.rs
let traces = tracer.as_ref().map(|provider| {
    tracing_opentelemetry::layer()
        .with_tracer(provider.tracer("ascend"))
        // Ascend's own spans only: dependencies such as wasmtime-wasi
        // open an INFO span per WASI call, thousands per grading run.
        .with_filter(filter::filter_fn(|meta| {
            meta.is_span() && *meta.level() <= tracing::Level::INFO && meta.target().starts_with("ascend")
        }))
});
```

`meta.is_span()` is a privacy decision as much as a volume one: the module comment says only spans are exported, never log events, so learner content in a log line cannot reach the trace store.

**Propagation.** OTel's "Context propagation" page defines it as the mechanism that moves context between services, and says the default propagator uses the W3C Trace Context headers. The caller injects the current span's context into the outgoing request; the callee extracts it and makes its span a child. This app does both, with the API side in `telemetry::trace_headers` and the grading service's side here:

```rust repo:crates/api/src/grading_service.rs
let span = tracing::info_span!("grade", cases = job.cases.len());
// Continue the API's trace; without a traceparent this is a new one.
let _ = span.set_parent(telemetry::remote_context(&headers));
match service.grader.run(job).instrument(span).await {
```

A self-contained version of the round trip (no exporter, so it runs anywhere) prints the ids:

```text
request span:  trace c4be674c532588294a5e899d5901d173 span 49799176194b49f8
traceparent:   00-c4be674c532588294a5e899d5901d173-49799176194b49f8-01
grade span:    trace c4be674c532588294a5e899d5901d173 span b5a63121721730d8
```

The header is version `00`, the 16-byte trace id, the caller's 8-byte span id (the new span's parent), and flags `01` (sampled). The `grade` span has the same trace id and a new span id. Because the grading service is a separate process with its own secrets policy, its `remote_context` trusts only the trace context, which is safe: the worst a forged `traceparent` can do is attach a span to someone else's trace.

**Sampling.** Exporting every span of every request is expensive at scale. OTel's "Sampling" page distinguishes head sampling, decided as early as possible and therefore blind to how the trace turns out, from tail sampling, decided after seeing most of the trace (keep the slow and failed ones) at the cost of buffering and operating a collector. This app samples at the head with `Sampler::ParentBased(Box::new(Sampler::TraceIdRatioBased(ratio)))`: a new trace is kept with probability `ratio`, decided from the trace id, and a span with a sampled parent is always kept, so a trace is never half-exported between the API and the grader. With observability switched on, `.railway/railway.ts` sets the ratio to a fifth (`OTEL_TRACES_SAMPLE_RATIO: "0.2"`, "enough to debug with, bounded as traffic grows"). The consequence to remember in an incident: four out of five failed requests have no trace, so the log line with the `request_id` is the record you can always find.

**Resource attributes** describe the process rather than the request: `service.name`, `service.version` and `service.instance.id` (here `RAILWAY_REPLICA_ID`), set once on the provider in `telemetry::resource`, so every span and metric says which build on which replica produced it.

## Metrics: counters, histograms, and labels you can afford

Logs and traces answer "what happened to this request"; metrics answer "how many, how fast, how full" for all of them, cheaply enough to alert on. The Rust options are the OpenTelemetry metrics API (this app; instruments created on a `Meter` and exported by the SDK) and the `metrics` crate, a lightweight facade in the style of `log` whose `counter!`, `gauge!` and `histogram!` macros report to whichever recorder the binary installs (Prometheus exporters among them). With either, libraries record and the binary decides where the numbers go; with no exporter installed, as in this app's tests, every instrument is a no-op.

This app declares its instruments once in `crates/core/src/metrics.rs`. Two of them, and the question each answers:

```rust repo:crates/core/src/metrics.rs
/// Seconds, from fast API calls to long grading runs and AI streams.
const SECONDS: &[f64] = &[0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 120.0];
```

```rust repo:crates/core/src/metrics.rs
http_duration: seconds("http.server.request.duration", "HTTP request duration"),
```

```rust repo:crates/core/src/metrics.rs
grader_queue_wait: seconds("ascend.grader.queue_wait", "time waiting for a grading slot"),
```

- **`http.server.request.duration`**, a histogram labelled by method, route template and status code, answers "are we meeting our objectives?": its count by status gives the availability SLI and its buckets the latency SLI in `docs/SLO.md`. A histogram can only answer "what fraction was under X" exactly at a bucket boundary, which is why 0.25 is a boundary and the latency objective is 250 ms.
- **`ascend.grader.queue_wait`**, a histogram of time between asking for a grading slot and getting one, answers "are learners waiting because we are full?". It is a saturation signal: it rises before the grading latency objective is missed, and the remedy (more grader replicas) is different from the remedy for slow code.

That pair is the two checklists [observability in code](/learn/senior-craft/software-craft/observability-in-code) teaches: **RED** (rate, errors, duration) for anything that serves requests, **USE** (utilisation, saturation, errors) for anything with a capacity.

**Labels and cardinality.** Every distinct combination of label values is a separate time series that the backend stores for as long as it keeps data. The middleware in `middleware/metrics.rs` labels requests with the *matched route template* (`/api/problems/{slug}`), not the raw path, because raw paths would make one series per problem, per user id in a URL, per scanner probing random paths. The file's opening comment is the policy: labels are low-cardinality on purpose and never carry personal data, so no user ids, emails, code or messages. A user id belongs in a log field or a span attribute, where one value per request is the point.

## Panics are events too

A panic's default hook writes a plain-text line to stderr: no JSON, no request id, possibly not collected by a pipeline that parses JSON. Replace the hook once at start-up so a panic becomes one structured event, inside whatever span was current on the panicking thread:

```rust
/// Panics become one structured ERROR event, inside whatever span was current.
fn report_panics_through_tracing() {
    std::panic::set_hook(Box::new(|info| {
        let message = info.payload_as_str().unwrap_or("non-string panic payload");
        let location = info.location().map(|l| l.to_string()).unwrap_or_default();
        tracing::error!(panic.message = message, panic.location = location, "panic");
    }));
}
```

A handler that indexed an empty `Vec`, behind the request layers above:

```text
{"level":"ERROR","message":"panic","panic.message":"index out of bounds: the len is 0 but the index is 0","panic.location":"examples/request_span.rs:17:32","target":"request_span","span":{"method":"GET","request_id":"d827b690-d4f3-471f-93b4-eac9631b4d51","uri":"/boom","name":"request"}}
```

The panic now has the request id of the request that caused it. This app does not install such a hook; its panics reach stderr as text. That is a small, cheap push.

## Debugging async code: tracing as the runtime's eyes

`tokio-console` is "a debugging and profiling tool for asynchronous Rust applications" (console-subscriber 0.5's documentation): it shows every task, how long it has been idle or busy, how many times it was polled, and which resources (mutexes, semaphores, timers) it waits on. It is built on `tracing`: Tokio emits spans and events about its own tasks when compiled with its `tracing` feature and `RUSTFLAGS="--cfg tokio_unstable"`, and `console-subscriber` is a `Layer` that streams them to the console. That is why it is a development and staging tool rather than something left on in production, and why the [async mental model](/learn/rust/concurrency-and-async/the-async-mental-model) is worth having before you open it: a task "busy" for 300 ms between polls is blocking a worker thread.

## What must never be a field

Secrets (tokens, passwords, session cookies, API keys, connection strings); payment card data; personal data you do not need to debug (email addresses, names, IP addresses where the law treats them as personal); full request and response bodies; and anything users write (here, learners' code and messages to the coach, which is why this app exports spans but not events). The `#[instrument]` default records all of these the moment they become arguments, which is the strongest reason for `skip_all`. The configuration lesson's `SecretString` is the second line of defence: its `Debug` prints `[REDACTED]`, so even an accidental `?secret` field is safe.

## What the community settled on, and where it still argues

Settled: `tracing` rather than `log` for anything async (the `log` crate has no spans, so it cannot say which request a line belongs to; `tracing` can emit to `log` consumers and vice versa); constant messages with typed fields; `.instrument` for futures; one subscriber installed by the binary, never by a library; JSON in production; OpenTelemetry as the export format, through `tracing-opentelemetry`.

Still argued:

- **`#[instrument]` everywhere, or by hand.** Some teams put it on every public async function for free traces; others find the default argument recording too dangerous and the span volume too high. This course: `#[instrument(skip_all, fields(...))]` on functions that do I/O or take meaningful time, nothing on small helpers.
- **Logs or spans as the primary record.** Trace-first teams attach everything to spans and keep few log events; log-first teams treat traces as a sampled supplement. With head sampling at 20%, as here, logs are the only complete record, which settles it for this app.
- **The OpenTelemetry metrics API or the `metrics` crate.** OTel gives one SDK and one export path for traces and metrics; `metrics` is lighter and has the larger set of exporters. Either is fine; mixing them in one service is not.
- **Levels.** Whether a client error is WARN or INFO, and whether DEBUG belongs in production, varies by team. The rule that holds everywhere: ERROR means a person should look, so it must be rare and must mean the same thing in every module.

## When to break the rule

- **A command-line tool** is better served by plain `eprintln!` for messages meant for a human, with `tracing` for `-v` diagnostics.
- **Audit logs** (who changed what) are records, not telemetry: write them to a table in the same transaction as the change, not through a lossy, sampled, retention-limited pipeline.
- **A hot inner loop** gets no per-iteration events. Count in a local variable and emit one event, or one metric, when the loop ends.
- **Interpolating into the message** is fine for text meant only for a human that you will never query, such as a one-off boot banner.

## How it fails in production

**Symptom: in the trace store, requests appear nested inside unrelated requests, and log lines carry the wrong `request_id`.** Diagnosis: a `span.enter()` guard held across `.await`, or a `tokio::spawn` without `.instrument(Span::current())`, so work ran under whichever span the thread had last. Fix: `.instrument` everywhere a future is built, and the `await_holding_invalid_type` configuration above so clippy catches the next one.

**Symptom: a security review finds passwords and tokens in the log index going back months.** Diagnosis: `#[instrument]` on a login or token-exchange function records every argument with `Debug`, or a `?request` field dumped a whole struct. Fix: `skip_all` with explicit `fields`, secrets wrapped in `SecretString`, and a test that captures events with a custom `Layer` and asserts the secret is absent. Then the hard part: purging the index and rotating every exposed credential.

**Symptom: the metrics bill, or Prometheus's memory, grows every day with flat traffic.** Diagnosis: a high-cardinality label, usually a raw path with ids in it or a user id, creating a new series per value. Fix: route templates and bounded enums as labels; identifiers in logs and traces only.

**Symptom: the error-rate alert pages twice for every failure, and the on-call opens three log lines to find the cause.** Diagnosis: errors reported at every layer (`#[instrument(err)]` on each function, or `error!` then `return Err`), plus the framework's own failure logging. Fix: propagate with context, report once at the boundary with `error.chain`, and alert on the request-duration metric's 5xx count rather than on log lines.

## What a reviewer flags

- **`span.enter()` or `let _guard = …` in an `async fn`.** Use `.instrument(span)`; for a synchronous section, `span.in_scope(|| …)`.
- **`#[instrument]` without `skip` or `skip_all`** on a function that takes credentials, request bodies, connections or anything large.
- **`#[instrument(err)]` on more than one layer of a call chain**, or `error!` followed by `return Err(e)`.
- **Values interpolated into the message.** Constant message, values in fields.
- **`tokio::spawn(fut)` in request code without `.instrument(Span::current())`.**
- **A user id, email or raw path as a metric label.**
- **A library that calls `tracing_subscriber::fmt::init()`.** Only the binary installs a subscriber.
- **An outbound call with no span of its own.**

## Exercises

The exercise sandbox does not include `tracing`, so both exercises use a two-method stand-in: a `Recorder` trait with `event(level, message, fields)`, which production code would implement over `tracing` and the tests implement with a fake that captures every event, the same way a capturing `Layer` tests real instrumentation.

```exercise
id: report-once-with-the-chain
title: "Fix it: one report per failure, with the whole chain"
prompt: |
  `GET /orders/{id}` logs the way the opening habit does: `load_order` reports every failure it
  sees, `handle` reports it again with the request id pasted into the message, a missing order is
  logged at ERROR, and no report says why the database failed.

  Make the boundary, `handle`, the only place that reports:

  - a database failure produces exactly one ERROR event, with a constant message and two fields:
    `request_id` (text) and `error.chain` (text: the `Display` of each error in the `source()`
    chain, outermost first, joined with `": "`);
  - a missing order (404) and a found order (200) produce no ERROR events;
  - the statuses stay 200, 404 and 500.

  Leave `Level`, `Value`, `Recorder`, `DbError`, `Db` and `OrderError` as they are. The tests call
  only `handle`, so you may change `load_order`'s signature. Done when the tests pass and clippy is
  quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;
    use std::error::Error;
    use std::fmt;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    pub enum Level {
        Debug,
        Info,
        Warn,
        Error,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Value {
        U64(u64),
        Str(String),
    }

    /// Where events go: `tracing` in production, a recording fake in the tests.
    /// Leave it as it is.
    pub trait Recorder {
        fn event(&self, level: Level, message: &str, fields: &[(&'static str, Value)]);
    }

    /// The database driver's error. Leave it as it is.
    #[derive(Debug)]
    pub struct DbError {
        pub detail: String,
    }

    impl fmt::Display for DbError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "query failed: {}", self.detail)
        }
    }

    impl Error for DbError {}

    /// An in-memory stand-in for the orders table: id to total in cents. When
    /// `failure` is set, every query fails with it. Leave it as it is.
    pub struct Db {
        pub orders: HashMap<u64, u64>,
        pub failure: Option<String>,
    }

    impl Db {
        pub fn total(&self, id: u64) -> Result<Option<u64>, DbError> {
            match &self.failure {
                Some(detail) => Err(DbError {
                    detail: detail.clone(),
                }),
                None => Ok(self.orders.get(&id).copied()),
            }
        }
    }

    #[derive(Debug)]
    pub enum OrderError {
        NotFound(u64),
        Store { id: u64, source: DbError },
    }

    impl fmt::Display for OrderError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                OrderError::NotFound(id) => write!(f, "order {id} not found"),
                OrderError::Store { id, .. } => write!(f, "loading order {id}"),
            }
        }
    }

    impl Error for OrderError {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            match self {
                OrderError::NotFound(_) => None,
                OrderError::Store { source, .. } => Some(source),
            }
        }
    }

    pub fn load_order(rec: &dyn Recorder, db: &Db, id: u64) -> Result<u64, OrderError> {
        match db.total(id) {
            Ok(Some(total)) => Ok(total),
            Ok(None) => {
                rec.event(Level::Error, &format!("order {id} not found"), &[]);
                Err(OrderError::NotFound(id))
            }
            Err(e) => {
                rec.event(Level::Error, &format!("database error: {e}"), &[]);
                Err(OrderError::Store { id, source: e })
            }
        }
    }

    /// `GET /orders/{id}`: the HTTP status of the response.
    pub fn handle(rec: &dyn Recorder, db: &Db, request_id: &str, id: u64) -> u16 {
        match load_order(rec, db, id) {
            Ok(_) => 200,
            Err(e) => {
                rec.event(
                    Level::Error,
                    &format!("request {request_id} failed: {e}"),
                    &[],
                );
                match e {
                    OrderError::NotFound(_) => 404,
                    OrderError::Store { .. } => 500,
                }
            }
        }
    }
test_file:
  rust: |
    use std::cell::RefCell;
    use std::collections::HashMap;

    use exercise::*;

    /// Records every event, the way a test subscriber would.
    #[derive(Default)]
    struct Captured {
        events: RefCell<Vec<(Level, String, Vec<(&'static str, Value)>)>>,
    }

    impl Recorder for Captured {
        fn event(&self, level: Level, message: &str, fields: &[(&'static str, Value)]) {
            self.events
                .borrow_mut()
                .push((level, message.to_string(), fields.to_vec()));
        }
    }

    impl Captured {
        fn errors(&self) -> Vec<(String, Vec<(&'static str, Value)>)> {
            self.events
                .borrow()
                .iter()
                .filter(|(level, _, _)| *level == Level::Error)
                .map(|(_, message, fields)| (message.clone(), fields.clone()))
                .collect()
        }

        fn dump(&self) -> String {
            format!("{:#?}", self.events.borrow())
        }
    }

    fn field<'a>(fields: &'a [(&'static str, Value)], name: &str) -> Option<&'a Value> {
        fields.iter().find(|(n, _)| *n == name).map(|(_, v)| v)
    }

    fn healthy() -> Db {
        Db {
            orders: HashMap::from([(1, 2500)]),
            failure: None,
        }
    }

    fn broken() -> Db {
        Db {
            failure: Some("connection to 10.0.4.7:5432 refused".to_string()),
            ..healthy()
        }
    }

    const REQUEST_ID: &str = "c65cdeae-eaf5-41f4-a2bc-635aeda359a6";

    #[test]
    fn statuses_are_200_404_and_500() {
        let rec = Captured::default();
        assert_eq!(handle(&rec, &healthy(), REQUEST_ID, 1), 200);
        assert_eq!(handle(&rec, &healthy(), REQUEST_ID, 7), 404);
        assert_eq!(handle(&rec, &broken(), REQUEST_ID, 1), 500);
    }

    #[test]
    fn a_success_reports_no_error() {
        let rec = Captured::default();
        handle(&rec, &healthy(), REQUEST_ID, 1);
        assert!(rec.errors().is_empty(), "events: {}", rec.dump());
    }

    #[test]
    fn a_missing_order_is_not_an_error_event() {
        let rec = Captured::default();
        handle(&rec, &healthy(), REQUEST_ID, 7);
        assert!(
            rec.errors().is_empty(),
            "a 404 is the client's business, not an ERROR; events: {}",
            rec.dump()
        );
    }

    #[test]
    fn a_database_failure_is_reported_exactly_once() {
        let rec = Captured::default();
        handle(&rec, &broken(), REQUEST_ID, 1);
        let errors = rec.errors();
        assert_eq!(
            errors.len(),
            1,
            "expected one ERROR event for one failure; events: {}",
            rec.dump()
        );
    }

    #[test]
    fn the_report_carries_the_whole_chain() {
        let rec = Captured::default();
        handle(&rec, &broken(), REQUEST_ID, 1);
        let errors = rec.errors();
        let chain = errors
            .iter()
            .find_map(|(_, fields)| field(fields, "error.chain"))
            .unwrap_or_else(|| panic!("no ERROR event has an error.chain field: {}", rec.dump()));
        let Value::Str(chain) = chain else {
            panic!("error.chain should be text, got {chain:?}");
        };
        for part in ["loading order 1", "connection to 10.0.4.7:5432 refused"] {
            assert!(
                chain.contains(part),
                "error.chain should contain {part:?}, got {chain:?}"
            );
        }
    }

    #[test]
    fn the_request_id_is_a_field_not_part_of_the_message() {
        let rec = Captured::default();
        handle(&rec, &broken(), REQUEST_ID, 1);
        let errors = rec.errors();
        let (message, fields) = errors
            .first()
            .unwrap_or_else(|| panic!("no ERROR event: {}", rec.dump()));
        assert_eq!(
            field(fields, "request_id"),
            Some(&Value::Str(REQUEST_ID.to_string())),
            "events: {}",
            rec.dump()
        );
        assert!(
            !message.contains(REQUEST_ID),
            "the message should be constant, with the id in a field: {message:?}"
        );
    }
hints:
  - "`load_order` does not need the recorder at all: it adds context (`OrderError::Store { id, source }`) and returns. Whoever handles the error decides whether it is worth reporting."
  - "`std::iter::successors(Some(e), |&e| e.source())` walks the chain; map each error to `to_string()` and join with `\": \"`. Take the error as `&(dyn Error + 'static)`."
  - "Match `Err(OrderError::NotFound(_))` to 404 without an event, and report only in the arm that returns 500."
time_limit_ms: 3000
```

```exercise
id: fields-not-strings
title: "Make it idiomatic: fields, not strings"
prompt: |
  `record_order` emits the right events at the right levels, and every test passes. But each event
  is a sentence built with `format!`, so the dashboards cannot filter on an order or sum totals.
  The reviewer asks for structured events:

  - every message is a string literal that names the event ("order placed", "coupon applied",
    "order needs review"), so no `format!` and no message built at run time;
  - every value is a field with the names the dashboards use: `order_id`, `user_id` and
    `total_cents` as `Value::U64`, and `coupon` as `Value::Str`;
  - the card number is never recorded, in any form.

  Done when the tests still pass, clippy is quiet, and no message is built with `format!` or passed
  as anything but a literal.
languages: [rust]
starter:
  rust: |
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    pub enum Level {
        Debug,
        Info,
        Warn,
        Error,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Value {
        U64(u64),
        Str(String),
    }

    /// Where events go: `tracing` in production, a recording fake in the tests.
    /// Leave it as it is.
    pub trait Recorder {
        fn event(&self, level: Level, message: &str, fields: &[(&'static str, Value)]);
    }

    pub struct Order<'a> {
        pub order_id: u64,
        pub user_id: u64,
        pub total_cents: u64,
        pub coupon: Option<&'a str>,
        pub card_number: &'a str,
    }

    /// Orders above this total are flagged for review.
    pub const REVIEW_ABOVE_CENTS: u64 = 100_000;

    /// Records what happened to an order. (Charging the card is elsewhere.)
    pub fn record_order(rec: &dyn Recorder, order: &Order) {
        rec.event(
            Level::Info,
            &format!(
                "order {} placed by user {} for {} cents",
                order.order_id, order.user_id, order.total_cents
            ),
            &[],
        );
        if let Some(code) = order.coupon {
            rec.event(
                Level::Info,
                &format!("coupon {code} applied to order {}", order.order_id),
                &[],
            );
        }
        if order.total_cents > REVIEW_ABOVE_CENTS {
            rec.event(
                Level::Warn,
                &format!(
                    "order {} needs review: {} cents",
                    order.order_id, order.total_cents
                ),
                &[],
            );
        }
    }
test_file:
  rust: |
    use std::cell::RefCell;

    use exercise::*;

    /// Records every event, the way a test subscriber would.
    #[derive(Default)]
    struct Captured {
        events: RefCell<Vec<(Level, String, Vec<(&'static str, Value)>)>>,
    }

    impl Recorder for Captured {
        fn event(&self, level: Level, message: &str, fields: &[(&'static str, Value)]) {
            self.events
                .borrow_mut()
                .push((level, message.to_string(), fields.to_vec()));
        }
    }

    impl Captured {
        fn count(&self, level: Level) -> usize {
            self.events
                .borrow()
                .iter()
                .filter(|(l, _, _)| *l == level)
                .count()
        }

        /// Everything an event says: its message and its field values as text.
        fn texts(&self) -> Vec<String> {
            self.events
                .borrow()
                .iter()
                .map(|(_, message, fields)| {
                    let mut text = message.clone();
                    for (_, value) in fields {
                        match value {
                            Value::U64(n) => text.push_str(&format!(" {n}")),
                            Value::Str(s) => text.push_str(&format!(" {s}")),
                        }
                    }
                    text
                })
                .collect()
        }

        fn dump(&self) -> String {
            format!("{:#?}", self.events.borrow())
        }
    }

    fn order(total_cents: u64, coupon: Option<&str>) -> Order<'_> {
        Order {
            order_id: 9041,
            user_id: 77,
            total_cents,
            coupon,
            card_number: "4242424242424242",
        }
    }

    #[test]
    fn an_order_is_one_info_event() {
        let rec = Captured::default();
        record_order(&rec, &order(2500, None));
        assert_eq!(rec.count(Level::Info), 1, "events: {}", rec.dump());
        assert_eq!(rec.count(Level::Warn), 0, "events: {}", rec.dump());
    }

    #[test]
    fn a_coupon_and_a_large_order_add_their_own_events() {
        let rec = Captured::default();
        record_order(&rec, &order(250_000, Some("SPRING10")));
        assert_eq!(rec.count(Level::Info), 2, "events: {}", rec.dump());
        assert_eq!(rec.count(Level::Warn), 1, "events: {}", rec.dump());
    }

    #[test]
    fn every_event_still_carries_its_values() {
        let rec = Captured::default();
        record_order(&rec, &order(250_000, Some("SPRING10")));
        let texts = rec.texts();
        let placed = &texts[0];
        for value in ["9041", "77", "250000"] {
            assert!(
                placed.contains(value),
                "the first event lost {value}: {}",
                rec.dump()
            );
        }
        assert!(
            texts[1].contains("SPRING10") && texts[1].contains("9041"),
            "the coupon event lost its values: {}",
            rec.dump()
        );
        assert!(
            texts[2].contains("9041") && texts[2].contains("250000"),
            "the review event lost its values: {}",
            rec.dump()
        );
    }

    #[test]
    fn fields_use_the_agreed_names_and_types() {
        let rec = Captured::default();
        record_order(&rec, &order(250_000, Some("SPRING10")));
        for (_, _, fields) in rec.events.borrow().iter() {
            for (name, value) in fields {
                let ok = match *name {
                    "order_id" | "user_id" | "total_cents" => matches!(value, Value::U64(_)),
                    "coupon" => matches!(value, Value::Str(_)),
                    _ => false,
                };
                assert!(
                    ok,
                    "field {name} = {value:?}: the dashboards expect order_id, user_id and \
                     total_cents as numbers and coupon as text"
                );
            }
        }
    }

    #[test]
    fn the_card_number_is_never_recorded() {
        let rec = Captured::default();
        record_order(&rec, &order(250_000, Some("SPRING10")));
        for text in rec.texts() {
            assert!(
                !text.contains("4242424242424242"),
                "the card number was recorded: {text}"
            );
        }
    }
forbid:
  - pattern: '\bformat!'
    message: "Put the values in fields; the message is a constant that names the event."
  - pattern: '\.event\(\s*Level::\w+\s*,\s*[^"\s]'
    message: "Pass the message as a string literal, such as \"order placed\"; values go in the fields slice."
hints:
  - "The order id appears in all three events. Build the field once, `let order_id = (\"order_id\", Value::U64(order.order_id));`, and clone it where you need it."
  - "`&[(\"total_cents\", Value::U64(order.total_cents))]` is a field slice; the coupon is text, `Value::Str(code.to_string())`."
time_limit_ms: 3000
```

## Senior signals

- You can explain why `span.enter()` across `.await` produces wrong parentage, fix it with `.instrument`, and make clippy catch it with `await_holding_invalid_type`.
- You treat field names as an API, messages as constant event names, and `%`/`?` as a choice between `Display` and `Debug`.
- You put `skip_all` and explicit `fields` on `#[instrument]` wherever an argument could be a secret or large, and you know its defaults (every argument, `Debug`, INFO).
- You report each failure once, at the boundary, with the cause chain as an explicit field, and you know which formatter drops `source()`.
- You can trace a request id from the sanitising middleware to the response header, and a `traceparent` from one service's span into the next.
- You can quote what logging costs (a disabled event is a fraction of a nanosecond; an enabled JSON line about half a microsecond, more inside spans) and where that matters.
- You keep metric labels bounded, choose histogram buckets around your objectives, and know which signal is RED and which is USE.

## Check yourself

```quiz
- q: |-
    Two tasks run this function concurrently on a current-thread runtime, for ids 1 and 2. Where does the "done" line for id 1 appear?

    ```rust
    use std::time::Duration;

    pub async fn handle(id: u64, ms: u64) {
        let span = tracing::info_span!("request", id);
        let _guard = span.enter();
        tokio::time::sleep(Duration::from_millis(ms)).await;
        tracing::info!("done");
    }
    ```
  options: ["Inside `request{id=1}` only, because each task owns its span", "Possibly inside `request{id=2}`, since the guard is per thread", "It does not compile: `Entered` cannot be held across `.await`", "Nowhere: the guard is dropped at the first `.await`"]
  answer: 1
  explanation: >-
    Entering a span sets the current span for the thread until the guard drops, and the guard survives the await. While task 1 sleeps, task 2 runs on the same thread and enters its span on top, so lines can be attributed to the wrong request (this lesson's opening output shows "charge failed for order 1001" inside order 1002's span). It compiles, and no default lint warns; .instrument(span) attaches the span to the future instead of the thread.
- q: |-
    What does this record for a call `login("ada@example.com", "hunter2")`?

    ```rust
    #[tracing::instrument]
    pub async fn login(email: &str, password: &str) -> bool {
        tracing::info!("checking");
        !email.is_empty() && !password.is_empty()
    }
    ```
  options: ["A `login` span with `email` and `password` as fields", "Only the message, since `&str` arguments are never recorded", "A `login` span with no fields, since none were listed", "A `login` span with only `email`, since passwords are skipped"]
  answer: 0
  explanation: >-
    By default #[instrument] records every argument as a field on the span, using Debug for types that are not tracing values; &str is recorded as a string. Nothing recognises a password by name. skip(password), or skip_all with explicit fields, is the fix, and for a secret type, a Debug that redacts is a second line of defence.
- q: >-
    A service logs each failed request at three layers with #[instrument(err)] on the repository, the service and the handler. Production uses tracing-subscriber's JSON format. Which change does a reviewer ask for?
  options: ["Report once at the boundary, with the source chain as an explicit field", "Log at WARN in the inner layers and at ERROR in the handler only", "Keep all three, and add `err(Debug)` so each line has more detail", "Remove `err` from the inner two and keep it on the handler alone"]
  answer: 0
  explanation: >-
    One failure should be one report, written where the request context is, and it must carry the cause. err records the error's Display, which for the outermost error omits its sources, so keeping it only on the handler leaves one line that says "loading order 7" and not "connection refused". An explicit error.chain field built by walking source() survives any formatter. Downgrading the inner lines still logs one failure three times.
- q: >-
    A new metric counts checkouts with the labels route (a route template), status (an HTTP status code) and user_id. The service has 200,000 active users. Why does the reviewer object?
  options: ["Counters cannot carry more than two labels in OpenTelemetry", "Each user id makes new time series, so storage grows with users", "Route templates are high-cardinality and should be raw paths", "A status code label makes the counter impossible to aggregate"]
  answer: 1
  explanation: >-
    Every distinct combination of label values is a separate series that the backend stores and indexes, so a user id label multiplies the series count by the number of users. Route templates and status codes are bounded, which is why this app labels requests with the matched template rather than the raw path. A per-user question belongs in logs or traces, which carry one value per request.
- q: |-
    With an `info` filter installed, how often does this program call `expensive()`?

    ```rust
    fn expensive() -> String {
        "x".repeat(1_000_000)
    }

    fn main() {
        tracing_subscriber::fmt().with_env_filter("info").init();
        for _ in 0..3 {
            tracing::debug!(dump = %expensive(), "debug detail");
        }
        tracing::info!(dump = %expensive(), "summary");
    }
    ```
  options: ["Once: field values are evaluated only for enabled events", "Three times: the `info!` line is skipped as a duplicate", "Never: the `%` sigil defers formatting, so nothing calls it", "Four times: the arguments are evaluated before the filter runs"]
  answer: 0
  explanation: >-
    The macros check the level and the subscriber's interest first and build the field values only if the event is enabled, so the three debug! lines never call expensive() and the info! line calls it once. That is why disabled debug! lines cost a fraction of a nanosecond. The % sigil chooses Display over Debug for formatting; it does not skip evaluating the expression for an enabled event.
```
