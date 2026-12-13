---
slug: production-readiness
title: "Milestone 5: production readiness, measured"
description: Finish jobq for production with JSON logs that carry request ids, metrics labelled by route template, configuration that fails at start-up without printing secrets, separate liveness and readiness, a small non-root image, and a load test and CPU profile taken for real, ending in a written finding and the close of the Rust track.
minutes: 25
difficulty: hard
tags: [rust, capstone, tracing, metrics, prometheus, configuration, docker, profiling, perf, languages]
---
After milestone 4, `jobq` is correct. It is not yet something you would hand to the person on call. When it misbehaves at three in the morning, they need a log line they can find by request id, a dashboard that shows which endpoint is slow, a process that refuses a bad deploy before it takes traffic, an image they can roll out, and a measurement of where the time goes before anyone proposes a rewrite.

Milestone 5 is that work: `src/config.rs`, `src/telemetry.rs`, the logging half of `src/api/observe.rs`, `src/api/metrics.rs` with `GET /metrics`, the Dockerfile (already written in the starter: you build and run it), and two things no test checks: a load test with a CPU profile, and a short written finding. It is checked by `conformance/m5_production.py` and by `make lint` passing with the starter's `#![allow(...)]` deleted from `lib.rs`. Against the reference (a shared 32-thread Ryzen 9 9950X3D under WSL2, Rust 1.98.1, Postgres 17.11 in Docker, as for every number below):

```text
test_server_never_prints_the_password (m5_production.ConfigTest.test_server_never_prints_the_password) ... ok
test_server_refuses_bad_configuration (m5_production.ConfigTest.test_server_refuses_bad_configuration) ... ok
test_worker_refuses_bad_configuration (m5_production.ConfigTest.test_worker_refuses_bad_configuration) ... ok
test_a_lost_database_leaks_nothing_and_is_logged (m5_production.InternalErrorTest.test_a_lost_database_leaks_nothing_and_is_logged) ... ok
test_server_logs_json_lines_with_request_ids (m5_production.LogTest.test_server_logs_json_lines_with_request_ids) ... ok
test_worker_logs_json_lines (m5_production.LogTest.test_worker_logs_json_lines) ... ok
test_death_by_lease_expiry_counts (m5_production.MetricsTest.test_death_by_lease_expiry_counts) ... ok
test_http_metrics_use_route_templates (m5_production.MetricsTest.test_http_metrics_use_route_templates) ... ok
test_job_counters (m5_production.MetricsTest.test_job_counters) ... ok

----------------------------------------------------------------------
Ran 9 tests in 4.700s

OK
```

Budget 6 to 10 hours, an estimate: two or three for the code, the rest for the image, the load test, the profile and the note.

## The decisions this milestone forces

### What does a log line carry, and who logs an error?

The SPEC wants one JSON object per line on stdout, a `level`, a `request_id` on every line written for a request, an access line per request with method, path, status and `duration_ms` (a panicking handler's request included, answered 500), and every 5xx logged once at level error with the cause. `tracing` gives you the id without passing it around: a span opened by middleware around each request carries `request_id`, and every event inside inherits it ([observability with tracing](/learn/rust/services-in-rust/observability-with-tracing), "A span per request, with a request id"). The harder question is where the error is logged. If the store logs, the handler logs and the middleware logs, one failure becomes three lines with three partial stories; the same lesson's "Report an error once, at the boundary, with its chain" is the rule. Decide the one place before you write a single `error!`.

### Which labels may a metric have?

Every distinct label combination is a time series that the monitoring system stores and queries for as long as it keeps data. Method and status have a handful of values; the route template has eleven. The raw path has one value per job id, so a counter labelled with it grows without bound. The SPEC also asks for a `queue` label on the job counters, which is bounded only by how many queues you create: fine for tens, a problem for a queue per customer. Write down the bound for each label next to its declaration.

### When does configuration fail, and what may the message print?

At start-up, with a non-zero status, naming every bad variable at once, so that a deploy with three mistakes takes one fix, not three. A misconfigured reference:

```text
Error: invalid configuration

Caused by:
    JOBQ_ADDR: must be host:port, such as 127.0.0.1:8080, not "nonsense"
    JOBQ_LOG_LEVEL: must be debug, info, warn or error, not "loud"
    JOBQ_DB_TIMEOUT_MS: must be an integer from 1 to 60000, not "1.5"
exit status 1
```

The layout is `anyhow`'s report when `main` returns an error ([application errors with anyhow](/learn/rust/errors-and-types/application-errors-with-anyhow)). Every bad value is quoted except `DATABASE_URL`'s, which holds the password. [Configuration and start-up](/learn/rust/services-in-rust/configuration-and-startup) covers the one-`Config`-from-a-lookup shape the reference follows.

### What do `/healthz` and `/readyz` each promise?

Liveness says the process can make progress; if it fails, the platform restarts the container. Readiness says this replica can serve now; if it fails, traffic goes elsewhere and nothing restarts. So `/healthz` touches nothing, and `/readyz` checks the database and the shutdown flag. A restart cannot fix a database, and a liveness probe that checks one restarts every replica at once during the outage (the configuration lesson's "Health: liveness and readiness answer different questions").

### What goes in the image, and who is PID 1?

The starter's Dockerfile compiles with cache mounts and copies only the two binaries onto distroless (glibc and CA certificates, no shell), as a non-root user. Your binary is PID 1 there, so it must install its own SIGTERM handler or the signal is ignored. [Shipping binaries](/learn/rust/tooling-and-production/shipping-binaries) covers the choices this image did not take.

### Where does the time go?

Not by reading the code. [Performance and profiling](/learn/rust/tooling-and-production/performance-and-profiling) sets the discipline: a repeatable load, a profile under it, one measured change at a time. For an I/O-bound service there is a twist: a CPU profile shows where the processor spends its time, not where a request spends its latency.

## Working through it

1. **Configuration.** The variables read plainly so far, gathered into one `ServerConfig::from_lookup` that collects every problem; a hand-written `Debug` that leaves out the password. Check: `m5_production.ConfigTest`, and unit tests that pass a `HashMap` as the lookup.
2. **Logs.** The JSON subscriber in `telemetry::init`, the request span, the access line and the one error line in `observe`. Check: `LogTest` and `InternalErrorTest`.
3. **Metrics.** The starter's empty `Metrics` becomes a registry per router, labels from `MatchedPath`, job counters where jobs change state. Check: `MetricsTest`.
4. **Lint.** Delete the allowance in `lib.rs`; fix what clippy reports at `-D warnings` with `pedantic` on ([clippy, rustfmt and CI](/learn/rust/tooling-and-production/clippy-rustfmt-and-ci)). Check: `make lint`.
5. **Image, load, profile, note**, in the sections below.

### Reading a failing check

Not every assertion explains itself. From the first trap below:

```text
FAIL: test_http_metrics_use_route_templates (m5_production.MetricsTest.test_http_metrics_use_route_templates)
AssertionError: 0.0 not greater than or equal to 2
```

There is no sentence after the numbers, so go to the source. The traceback (trimmed here) names line 96 of `m5_production.py`: the test enqueued two jobs and expected `jobq_http_requests_total{method="POST",route="/v1/queues/{queue}/jobs",status="201"}` to have grown by at least 2. It grew by 0, because no series with that `route` label existed. The SPEC sentence is in "Metrics": `route` is "the endpoint's path template exactly as written in this document". The next assertions in the test, which never ran, would have said so in words.

## The traps

Each was reproduced in a scratch copy of the reference with one change.

### The path as a label

`observe` passes the request's path to the metrics instead of the matched template. The test fails as read above. What it costs: one Python process making 1,000 `GET`s of unknown job ids against each server:

```text
== raw path
before: 15 jobq_http_* series, /metrics 1518 bytes
after 1000 GETs of unknown jobs: 15030 series, /metrics 1795733 bytes
== reference
before: 15 jobq_http_* series, /metrics 1518 bytes
after 1000 GETs of unknown jobs: 45 series, /metrics 4117 bytes
```

Fifteen series per path (a counter, and a histogram with its buckets, sum and count): a scanner probing random URLs grows `/metrics` by 1.8 MB per thousand requests, in memory until restart and in the monitoring system for its whole retention.

### A configuration logged with a derived `Debug`

`ServerConfig` gets `#[derive(Debug)]` instead of its hand-written impl, and `main` logs it at start-up. `test_server_never_prints_the_password` starts the server against an unreachable database with a secret in the URL:

```text
AssertionError: 's3cret-pw-un8t6qhfaiho' unexpectedly found in '{"timestamp":"2026-12-13T14:20:32.948887Z","level":"INFO","message":"starting","config":"ServerConfig { database: PgConnectOptions { host: \\"127.0.0.1\\", port: 18692, hostaddr: None, socket: None, username: \\"jobq\\", password: Some(\\"s3cret-pw-un8t6qhfaiho\\"), …
```

sqlx 0.9.1's `PgConnectOptions` derives `Debug`, password included. Any type that holds a secret, directly or through a field, needs its own `Debug`, and a reviewer should read every `?config` in a log call as a possible leak.

### A health check that asks the database

`/healthz` pings the store. With the database gone, `InternalErrorTest`:

```text
AssertionError: GET /healthz answered 503, want 200. Body: {"error":{"code":"unavailable","message":"the database is not ready"}}
```

Where failed liveness means restart, every replica restarts during a database outage, fails its start-up check against the same database, and recovers only as fast as its restart backoff.

## The image

`make image` runs `docker build -t jobq-rust .`; in a scratch copy of the reference, with this machine's tag:

```bash
docker build -t author-rust-capstone-b-jobq .
docker image inspect author-rust-capstone-b-jobq --format '{{.Size}}'
```

The image was 61,947,447 bytes (61.9 MB); the layer holding both binaries, 13.3 MB; the rest is distroless and its glibc and `libstdc++`. The build step took 18.8 s only because the cargo cache mount was already warm here; a first build compiles every dependency. Run against the local database, the container answered `/readyz`, ran as user 65532, had no `sh` to `exec` into, and on `docker stop` logged `"signal":"SIGTERM"` and exited 0 in 0.22 s: the PID 1 check. Without the handler, `docker stop` waits ten seconds and sends SIGKILL.

## The load test

`load.py` sends a fixed rate of operations from eight keep-alive connections; `--mode cycle` makes each operation an enqueue, a claim and a complete, so claims contend for rows (the server here listened on another port):

```bash
python3 load.py --url http://127.0.0.1:8080 --rate 200 --duration 10 --mode cycle
```

```text
cycle: 2000 operations at 200/s for 10.0s, 8 threads, queue load-zkrdwesp

endpoint     count    per s   p50 ms   p90 ms   p99 ms   max ms
claim         2000    199.5     5.06     6.23    14.02   115.01
complete      2000    199.5     4.25     5.27    12.96   113.87
enqueue       2000    199.5     2.99     3.70    11.58   116.22

statuses: claim 200: 2000, complete 200: 2000, enqueue 201: 2000
warning: 28 operations started more than 50 ms late; add --threads or lower --rate, or the latencies above understate the server's
```

What to look at: the statuses first (a percentile of failures means nothing); then the warning. Here 28 operations started late and every endpoint's maximum is near 115 ms: one stall of the machine or the generator, so this run's tails say little. Then the shape: enqueue, complete, claim is also the order of how many statements each sends, a first hint that the database sets the latency. And repeat it: the next two runs had no warning and put claim's p50 at 6.88 and 6.45 ms; on this shared machine it has ranged from 4.0 to 6.9 ms.

## The profile

`perf` is not installed here and `kernel.perf_event_paranoid` is 2, so there is no root and no kernel profiling. As in the profiling lesson, `perf` 6.8.12 was extracted from Ubuntu's `linux-tools-6.8.0-71` package into a scratch directory, and the server, built with frame pointers and line tables (`RUSTFLAGS="-C force-frame-pointers=yes"`, `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`, `CARGO_PROFILE_RELEASE_STRIP=false`), was run as its child with user-only events (attaching to a running process was refused):

```bash
perf record -e cpu-clock:u -F 999 --user-callchains -g -o run.data -- ./target/release/jobq
perf report -i run.data --no-children --stdio --sort dso,sym -g none | rustfilt
```

`rustfilt` is needed because Rust 1.98's symbol names are in the v0 mangling, which this `perf` does not decode. Under 300 cycles a second for 15 seconds, twice, self time grouped by crate:

| Crate or library | Run 1 | Run 2 |
|---|---|---|
| libc and the vDSO (`malloc`, `free`, `clock_gettime`, `epoll_wait`) | 23.5% | 22.9% |
| `tokio` | 17.4% | 18.5% |
| `sqlx_postgres` and `sqlx_core` | 13.4% | 14.5% |
| `axum` and `hyper` | 9.5% | 8.7% |
| `jobq` | 5.8% | 5.3% |
| `tracing_subscriber` | 5.2% | 5.7% |
| `serde_json` | 3.7% | 3.4% |

The profile is flat: the hottest single function, in Tokio's scheduler, took 3.9% of samples. The number that matters is the total. Run 2 recorded 1,886 samples at 999 Hz over 16.1 s, about 1.9 CPU-seconds for 13,500 requests: roughly 140 microseconds of CPU per request, when the fastest endpoint's median is about 3 ms. For about 95% of each request's life the server is waiting, mostly on Postgres, and a CPU profile cannot show where.

### The finding: one round trip per request for a ping

So the question becomes how many times each request waits. A small proxy between the server and Postgres counted the server's writes, one per round trip, over 200 requests of each kind one at a time:

```text
== reference
enqueue    3.00 writes to Postgres per request
claim      7.03 writes to Postgres per request
complete   6.01 writes to Postgres per request
== no ping
enqueue    2.00 writes to Postgres per request
claim      6.03 writes to Postgres per request
complete   5.01 writes to Postgres per request
```

The second build differs in one line, `.test_before_acquire(false)`. sqlx's `test_before_acquire` defaults to true: every checkout pings the connection first, so an enqueue waits for Postgres three times instead of two. The Go reference's `pgxpool`, in v5.13.0, pings by default only a connection idle for at least a second: a likely cause of the small latency gap seen between the two references, though this lesson did not time the Go one. Timing the difference directly was inconclusive here: eight alternating rounds swung between the machine's two latency clusters for both builds, and only the round where both ran in the fast cluster showed a gap, about 0.7 ms at p50 on every endpoint, consistent with one round trip. The write count is the evidence; the timing is a hint.

The ping is not waste: it is why [the Postgres store](/learn/rust/capstone/the-postgres-store) saw a hung database caught inside `acquire_timeout`. A candidate that keeps most of that: turn the default off and ping in `before_acquire` only when `idle_for` exceeds a second, as pgxpool does, leaving the operation's Tokio timeout to catch a hang mid-query. Built in scratch, it sent 2.00, 6.03 and 5.01 writes per request and passed all 85 tests of milestones 2 to 5, the hung-database test included.

### The note you write

The deliverable is half a page, in the repository beside the code, that a reviewer could check:

1. **Setup**: machine, versions, build flags, load command, how many runs.
2. **Result**: the load table, and how much it moved between runs.
3. **Where the time goes**: the profile summary, and CPU per request against latency per request.
4. **Finding**: one hypothesis, the evidence for it, and how you measured it in a way the noise could not hide.
5. **Change**: what you would change, what it risks, and the test that guards the risk.
6. **What you did not measure**: with the reasons.

This lesson's own note, condensed: *About 140 µs of CPU per request against 3 to 7 ms of latency: I/O bound. sqlx pings every connection on checkout, one extra round trip per request. Pinging only idle connections removes it and keeps the suite green; a hung database then relies on the per-operation timeout, which m3 tests. Not measured: saturation, or a quiet machine.*

## Build it first. Then come back.

Stop here until `make conformance M=m5` and `make lint` pass, your image runs and stops cleanly, and your note exists.

## Reviewing against the reference

### Logs: the subscriber, set once

```rust repo:capstones/rust/reference/src/telemetry.rs
pub fn init(level: LevelFilter) {
    tracing_subscriber::fmt()
        .json()
        .with_max_level(level)
        .flatten_event(true)
        .with_current_span(true)
        .with_span_list(false)
        .with_writer(std::io::stdout)
        .init();
}
```

`flatten_event` puts the event's fields at the top level, so `level`, `message` and `status` are where a log query expects them; `with_current_span` adds the `request` span's fields under `span`, which is where the suite finds `request_id`. A real line from the reference:

```text
{"timestamp":"2026-12-13T15:26:12.241315Z","level":"INFO","message":"request","method":"POST","path":"/v1/queues/emails/jobs","route":"/v1/queues/{queue}/jobs","status":201,"duration_ms":5.881577,"target":"jobq::api::observe","span":{"request_id":"lesson-6-demo","name":"request"}}
```

A 5xx's error line is written in the same middleware, from a `Report` the response carries, so nothing logs what it returns. A panicking handler takes the same path: `CatchPanicLayer`, inside `observe`, turns it into a 500 that is logged and counted like any other, and `main` installs a panic hook, after `init`, that keeps the panic's location and backtrace instead of printing them to stderr whenever the panic happens inside a request's span:

```rust repo:capstones/rust/reference/src/telemetry.rs
        let in_request = tracing::Span::current()
            .metadata()
            .is_some_and(|span| span.name() == "request");
```

So one JSON error line carries the request id, the message and the stack; `tests/panic.rs` checks that, and the access line with its `duration_ms`.

### Metrics: the template, from routing

```rust repo:capstones/rust/reference/src/api/observe.rs
    // Routing has happened (this middleware wraps each route), so the matched
    // template is known; only the fallback has none.
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map_or("unmatched", MatchedPath::as_str)
        .to_owned();
```

`MatchedPath` is axum's record of the template that routed the request, there because `observe` is added with `Router::layer`, which wraps each route. A registry per router means each test counts only its own requests.

### Configuration: a `Debug` written by hand

```rust repo:capstones/rust/reference/src/config.rs
impl fmt::Debug for ServerConfig {
    /// Shows where the database is, but not the credentials.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let db = &self.database;
        f.debug_struct("ServerConfig")
            .field(
                "database",
                &format_args!(
                    "{}:{}/{}",
                    db.get_host(),
                    db.get_port(),
                    db.get_database().unwrap_or("")
                ),
            )
```

The second trap is what this impl prevents. A newtype `Secret(String)` with a redacting `Debug` would protect every future struct that holds a secret, not only this one; that is the more durable choice once there is a second secret.

### Readiness: two reasons to say no

```rust repo:capstones/rust/reference/src/api/handlers.rs
pub(super) async fn readyz<S: Store>(State(app): AppState<S>) -> Result<Json<Status>, ApiError> {
    if app.shutdown.is_cancelled() {
        return Err(ApiError::ShuttingDown);
    }
    app.store.ping().await.map_err(ApiError::NotReady)?;
    Ok(Json(OK))
}
```

The shutdown token is checked first, so a draining server sheds traffic whatever its database says.

### The pool's ping: where the reference could choose differently

The reference keeps sqlx's default `test_before_acquire`: one round trip per request buys a second defence against dead connections. Dropping it is the cheapest latency win in the service; a team that does relies on the operation timeout alone, and should keep a test, like m3's, that hangs the database.

### The image's runtime stage

```dockerfile repo:capstones/rust/reference/Dockerfile
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:54df941ed0d06a1bd95ef5e0ce391fd8d9f94b64782dc9a60062727849ee3f97
COPY --from=build /out/jobq /out/jobq-worker /usr/local/bin/
# Inside a container the server must listen on every interface to be reached.
ENV JOBQ_ADDR=0.0.0.0:8080
EXPOSE 8080
USER nonroot
ENTRYPOINT ["/usr/local/bin/jobq"]
```

`cc`, not `static`, because the binaries link glibc; musl could use `distroless/static`, at the allocator cost the shipping lesson measured. Both bases are pinned by digest.

### The same milestone in Go

The [Go track's milestone 5](/learn/go/capstone/production-readiness) gets its route label from the standard library: since Go 1.23 the `ServeMux` records the pattern that matched on the request, after the handler has run:

```go repo:capstones/go/reference/internal/api/observe.go
		route := routeLabel(r.Pattern) // set by the mux as it routed r
		elapsed := time.Since(start)
		s.metrics.requests.WithLabelValues(r.Method, route, strconv.Itoa(rec.status)).Inc()
```

Rust's version reads an extension the router inserted before the handler; Go's reads a field the mux filled in. Its images are static binaries on distroless, and its pool pings only idle connections, which is the finding above seen from the other side.

## Self-review checklist

- Every stdout line is one JSON object with a `level`; nothing else writes to stdout (SPEC, "Logs").
- Each request's lines carry its `request_id`, and a sane incoming `X-Request-Id` is echoed.
- Each 5xx, a handler's panic included, gets its access line and one error line with its cause; no response body contains it.
- Metric labels are bounded, and the bound for each is written beside its declaration; `route` is the template or `unmatched` (SPEC, "Metrics").
- A bad configuration exits non-zero, naming every bad variable at once, and no message or log line contains the password.
- `/healthz` touches nothing; `/readyz` checks the database and the shutdown flag.
- `make lint` passes at `-D warnings` with `pedantic` and no starter allowance left.
- The image builds from pinned bases, runs as non-root, and exits 0 on `docker stop` within a second.
- The load test was run at least three times, and the note says how much the results moved.
- The profile was taken under that load, with the tool and machine named, and the note's finding comes with a measurement that noise cannot explain away.

## What you can do now

You started this track writing Rust the way a Python engineer writes it in the first month: clones to quiet the borrow checker, `unwrap` on input, a `String` for every error, `Arc<Mutex<_>>` by reflex. You end it with a service whose types refuse illegal states, whose transactions roll back when a future is dropped, whose worker neither doubles nor strands a job, and whose behaviour under load you have measured. More useful still: you can review a Rust pull request for the things that compile and still go wrong.

Where to go next:

- **The other language.** [Go, Idiomatically](/learn/go/the-go-way/from-python-to-go) ends in the same service against the same suite. Read its reference beside this one; most differences are the languages'.
- **System design.** `jobq` is one box in a larger drawing. [Queues and async processing](/learn/system-design/building-blocks/queues-and-async-processing) is where a Postgres-backed queue stops being the right answer, and [designing for failure](/learn/system-design/senior-design-skills/designing-for-failure) generalises leases, timeouts and graceful degradation.
- **Case studies.** [The notification system](/learn/system-design/case-studies/notification-system) is a job queue at scale; [the tour of this repository](/learn/case-study-ascend/the-system/tour-of-the-repository) reads the production Rust service you have been quoting all along.

## Senior signals

- You decide where an error is logged before you write a log call, and every 5xx produces one line with its cause and the request's id.
- You treat every metric label as a cardinality budget and every `Debug` on a struct with a secret as a leak until proven otherwise.
- You keep liveness free of dependencies, and readiness honest about the database and about shutdown.
- You read an I/O-bound profile for what it cannot show, and switch to counting waits when CPU is not the bottleneck.
- You report a measurement from a shared machine with its spread, repeat it, and prefer a count that noise cannot move over a timing that it can.
- Your performance claims come with a candidate change, its risk, and the test that guards it.

## Check yourself

```quiz
- q: >-
    A learner labels `jobq_http_requests_total` with the request path instead of the matched route template. All the requests the dashboards need are still counted. Which review comment matters?
  options: ["Counters cannot have a path label; it must be a histogram", "Paths need URL-decoding, or the label values will be rejected", "Each job id makes new series, so memory and storage grow without bound", "The path should be lower-cased first, or series will be split by case"]
  answer: 2
  explanation: >-
    Every distinct label value is a separate series in the process and in the monitoring system. Measured, 1,000 GETs of unknown job ids grew the raw-path server's /metrics from 15 series to 15,030 and 1.8 MB, against 45 series with templates. The suite also fails it, because the SPEC's route label is the template. Case, decoding and metric type are not the problem.
- q: >-
    `ServerConfig` derives Debug, and `main` logs `info!(config = ?config, "starting")`. The config holds sqlx's `PgConnectOptions`. What does the suite report?
  options: ["`test_server_never_prints_the_password`, finding it in the log line", "`ConfigTest` fails only if the log level is debug", "A compile error, since `PgConnectOptions` does not implement Debug", "Nothing: sqlx's options type redacts the password in its Debug"]
  answer: 0
  explanation: >-
    sqlx 0.9.1's PgConnectOptions derives Debug, so the password appears as password: Some("...") in the start-up line, which the test finds in the server's output. The line is at info, the default level. The fix is a hand-written Debug for anything holding a secret, or a Secret newtype with a redacting Debug, plus reading every ?config in a log call as a possible leak.
- q: >-
    A team's `/healthz` runs `SELECT 1` against the database, and the platform restarts a container whose liveness check fails. What happens during a ten-minute database outage?
  options: ["Traffic shifts to healthy replicas until the database recovers", "Every replica is restarted repeatedly, and none of them can help", "Each replica returns 503 on /healthz and keeps serving its cache", "Nothing, because liveness probes ignore 503 responses"]
  answer: 1
  explanation: >-
    A failed liveness probe means restart, and a restart cannot fix the database, so every replica restarts, then fails its start-up database check, and the loop continues until the database returns; recovery then waits on the restart backoff. Readiness is the probe that moves traffic away without restarting. The SPEC's /healthz touches nothing, and the suite checks that it answers 200 while the database is gone.
- q: >-
    Under a steady load, a CPU profile of the server is flat, and it used about 140 µs of CPU per request against 3 to 7 ms of latency. What is the most useful next measurement?
  options: ["A rebuild with a faster allocator, since malloc tops the list", "A benchmark of serde_json, the largest application-level crate", "Counting how many times each request waits on the database", "A longer profile at a higher sampling rate, to resolve the flat part"]
  answer: 2
  explanation: >-
    The process is busy for about 5% of each request's life, so CPU work cannot explain the latency; the rest is waiting, which a CPU profile does not sample. Counting round trips per request found one more than the statements need, from sqlx's ping on every checkout. A longer CPU profile would sharpen the 5%, and swapping the allocator or optimising JSON would shave part of 140 µs.
- q: >-
    Two builds are timed with load.py on a shared machine, alternating, five rounds each. Claim p50 ranges from 4.0 to 6.8 ms for both builds, in two clusters. What should the written note say?
  options: ["The best run of each build, since that is closest to the true cost", "Nothing about timing; a shared machine invalidates every result", "That the build with the lower median of the ten runs is faster", "That timing was inconclusive here, with a count that does not depend on noise"]
  answer: 3
  explanation: >-
    When the spread between runs of one build is larger than the effect, a median or a best run picks a winner by chance. Saying so, with the spread, is honest, and a measurement noise cannot move (writes per request through a counting proxy: 3 against 2 for an enqueue) carries the conclusion. A shared machine does not invalidate everything; it limits what timing alone can show.
- q: >-
    The reference's image is 61.9 MB, distroless `cc`, running as a non-root user, with the binary as its entrypoint. Which change risks `docker stop` taking ten seconds and ending in SIGKILL?
  options: ["Running as root instead of the `nonroot` user", "Installing SIGTERM handlers lazily, after migrations and connecting", "Switching the base to `distroless/static` with a musl build", "Removing `EXPOSE 8080` from the Dockerfile"]
  answer: 1
  explanation: >-
    The binary is PID 1 in the container, and the kernel does not apply the default action of SIGTERM to PID 1: without a handler installed, the signal is ignored. If the handler is installed only after slow start-up steps, a stop during them waits out Docker's ten seconds and ends in SIGKILL. The base image, the user and EXPOSE do not change how the signal is delivered.
```
