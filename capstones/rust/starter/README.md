# jobq in Rust: the starter

You build `jobq`, the service [`SPEC.md`](../../SPEC.md) describes: a durable job queue over HTTP on
Postgres (`jobq`), and a worker that claims and runs its jobs (`jobq-worker`). This project is the
skeleton of it, laid out the way the [reference](../reference/) is: every module, type and
signature you need to start is here, with a doc comment that says what it is for, and every body is a
`todo!()` that says what belongs there. Work through the milestones in order; each one ends with
checks that tell you it is done. Compare with the reference when a milestone passes, not before.

You need Rust 1.98.1 or later, Docker (for Postgres, from milestone 3) and Python 3.11+ (for the
conformance suite). `make help` lists the targets.

The starter compiles and passes clippy as it is (`make lint`), thanks to an allowance at the top of
`src/lib.rs` for unwritten code. Delete it when the last `todo!()` is gone.

Each milestone's checks need only that milestone's work and the earlier ones'. They do start your
programs with environment variables, though, so read each variable as you reach it, plainly
(`std::env::var` with SPEC.md's default); milestone 5 gathers them into `src/config.rs`, validates
them and reports bad values:

| From milestone | Server | Worker |
|---|---|---|
| 2 | `JOBQ_ADDR`, `JOBQ_BACKOFF_SCALE_MS` (the suite expects 20; `make run` sets it) | |
| 3 | `DATABASE_URL`, `JOBQ_DB_TIMEOUT_MS` | |
| 4 | `JOBQ_SHUTDOWN_TIMEOUT_MS` | `JOBQ_URL`, `JOBQ_QUEUE`, `JOBQ_WORKER_ID`, `JOBQ_CONCURRENCY`, `JOBQ_LEASE_SECONDS`, `JOBQ_POLL_MS`, `JOBQ_SHUTDOWN_TIMEOUT_MS` |
| 5 | `JOBQ_LOG_LEVEL`; every variable validated | `JOBQ_LOG_LEVEL`; every variable validated |

`src/api/metrics.rs`'s `Metrics` is an empty value until milestone 5, so that the router can hold
one from milestone 2.

The lessons named below are those of the track "Rust, Idiomatically", by module and lesson.

## Milestone 1: domain and errors

Write the job's state machine, the validation of every value a client chooses, the backoff and the
error type, as types and pure functions with no I/O.

- `src/rules.rs`: the validated values (`QueueName`, `WorkerId`, `IdempotencyKey`, the bounded
  integers) and `backoff`.
- `src/job.rs`: `Job::new`, the transitions (`claim`, `expire`, `heartbeat`, `complete`, `fail`,
  `cancel`), readiness, claim order, `Stats::add`, `to_micros`.
- `src/error.rs`: `Error::invalid` and `is_retryable`. The variants are given, since the tests
  match on them; check them against SPEC.md's error table.

Done when `cargo test --lib` passes: the 22 tests beside the code fail now, one `todo!()` each.

Lessons: Errors and types that carry meaning (`errors-as-values`, `library-errors-with-thiserror`,
`make-illegal-states-unrepresentable`); Traits and API design (`the-standard-traits`,
`the-api-guidelines`); Ownership as API design (`borrowing-in-signatures`).

## Milestone 2: HTTP

Every endpoint, with validation, the error format, request ids and the body limit, on a store in
memory.

- `src/store/memory.rs`: `MemoryStore`, behind the `Store` trait in `src/store.rs`.
- `src/api.rs` and `src/api/`: the router, the handlers, a JSON body extractor that checks in the
  spec's order (415, 413, 400, then 404), `ApiError` and its `IntoResponse`, the one place where
  errors become statuses, and the request id half of `observe`.
- `src/main.rs`: serve `api::router(MemoryStore::new(...), ...)` on `JOBQ_ADDR` (default
  `127.0.0.1:8080`), with the backoff base from `JOBQ_BACKOFF_SCALE_MS`, using `axum::serve`.
  (SPEC.md makes `DATABASE_URL` required; at this milestone, ignore it.)

Done when `make run` in one terminal and `make conformance M=m2` in another pass. Write handler tests
of your own with `tower::ServiceExt::oneshot` as you go: they are faster than the suite.

Lessons: Building services: the tokio stack (`axum-and-tower`, `serde-in-depth`,
`testing-rust-services`); Errors and types that carry meaning (`errors-at-the-boundary`);
Concurrency and async (`async-traits-and-lifetimes`, `shared-state-in-async`); Traits and API design
(`traits-generics-and-dyn`).

## Milestone 3: Postgres

The same API on a real database: migrations, transactions, `FOR UPDATE SKIP LOCKED` claims,
idempotency keys that hold under concurrency, a timeout on every query.

- `migrations/0001_create_jobs.sql`: the schema (its comment lists what it must hold).
- `src/store/postgres.rs`: `PgStore`.
- `src/main.rs`: connect and migrate before listening; `DATABASE_URL` is required from now on.

Done when `make db`, `make run` and `make conformance M=m3` pass, and a contract test suite of your
own runs the same tests against both stores (one generic test function per behaviour, run for each
store; the Postgres run skipped with a message when `DATABASE_URL` is unset).

Lessons: Building services: the tokio stack (`databases-with-sqlx-and-seaorm`,
`testing-rust-services`); Concurrency and async (`tasks-cancellation-and-structured-concurrency`);
Traits and API design (`macros-and-when-not-to`).

## Milestone 4: the worker, and graceful shutdown

The worker, with bounded concurrency, heartbeats, cancellation and a graceful shutdown, and the
server's graceful shutdown.

- `src/worker.rs`, `src/worker/client.rs`, `src/worker/kinds.rs`, `src/bin/jobq-worker.rs`.
- `src/serve.rs` and `src/shutdown.rs`: stop accepting on SIGTERM or SIGINT, report not ready, finish
  requests in flight for up to the shutdown timeout, exit 0; a timeout on every inbound operation.

Done when `make conformance M=m4` passes. The worker takes its API as a trait (`worker::Api`) so that
you can test it against a fake server; do, on Tokio's paused clock (`#[tokio::test(start_paused =
true)]`), where heartbeat intervals and shutdown timeouts take no real time.

Lessons: Concurrency and async (`tasks-cancellation-and-structured-concurrency`,
`backpressure-and-blocking`, `shared-state-in-async`, `the-async-mental-model`); Building services:
the tokio stack (`configuration-and-startup`, `testing-rust-services`).

## Milestone 5: production

Structured logs, metrics, configuration validation, health and readiness, a small image, then a load
test and a profile.

- `src/config.rs`: both programs' configuration, validated at start-up.
- `src/telemetry.rs` and the rest of `src/api/observe.rs`: JSON logs with request ids, access logs,
  5xx logged once at level error. A handler's panic is one of those 5xx: add a panic net to the
  router (`tower_http::catch_panic::CatchPanicLayer`, inside `observe` so that it still sees the
  request) that answers 500 `internal`, and have the panic logged once, with its location and
  backtrace, under the request's id.
- `src/api/metrics.rs` and `GET /metrics`.
- `Dockerfile`: already written; check that `make image` builds and runs.
- A load test (`../../conformance/`'s load generator, or your own) and a profile of the server under
  it, with a short written finding: where the time goes, and what you would change.

Done when `make conformance M=m5` passes and `make lint` is clean without the starter's allowance.

Lessons: Building services: the tokio stack (`configuration-and-startup`,
`observability-with-tracing`); Errors and types that carry meaning (`application-errors-with-anyhow`);
Tooling, performance and production (`performance-and-profiling`, `shipping-binaries`,
`clippy-rustfmt-and-ci`, `cargo-workspaces-and-features`).
