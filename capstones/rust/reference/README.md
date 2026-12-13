# jobq in Rust: the reference

A complete implementation of [`SPEC.md`](../../SPEC.md): `jobq`, a durable job queue over HTTP on
Postgres, and `jobq-worker`, which claims jobs and runs them. It passes conformance milestones 2 to 5
and is the answer key for the [starter](../starter/): compare your design with it once yours works,
not before.

## Run it

You need Rust 1.98.1 or later, Docker (for Postgres), and Python 3.11+ (for the conformance suite).

```sh
make db                      # Postgres 17 on 127.0.0.1:5440 (../../docker-compose.yml)
make run                     # the server on 127.0.0.1:8080, backoff base 20 ms
make worker QUEUE=emails     # in another terminal: a worker on queue "emails"
make conformance M=m3        # in another terminal: milestone 3's checks against the running server
make check                   # cargo fmt --check, clippy -D warnings, cargo test
DATABASE_URL=postgres://jobq:jobq@127.0.0.1:5440/jobq cargo test   # the Postgres store's tests too
make image                   # the container image (about 62 MB: two binaries on distroless)
```

`make help` lists every target. The server reads its configuration from the environment
(`DATABASE_URL`, `JOBQ_ADDR`, `JOBQ_LOG_LEVEL`, `JOBQ_BACKOFF_SCALE_MS`, `JOBQ_SHUTDOWN_TIMEOUT_MS`,
`JOBQ_DB_TIMEOUT_MS`), as does the worker (`JOBQ_URL`, `JOBQ_QUEUE`, `JOBQ_WORKER_ID`,
`JOBQ_CONCURRENCY`, `JOBQ_LEASE_SECONDS`, `JOBQ_POLL_MS`, `JOBQ_SHUTDOWN_TIMEOUT_MS`,
`JOBQ_LOG_LEVEL`); SPEC.md has the rules.

## Layout

```
Cargo.toml              one package: a library and two thin binaries; strict lints
src/lib.rs              the crate's map, from the inside out
src/job.rs              milestone 1: the job, its state machine, claim order, stats (no I/O)
src/rules.rs            milestone 1: validated values (queue names, limits...) and the backoff
src/error.rs            the one error type, `jobq::Error`
src/store.rs            the Store trait; store/memory.rs (milestone 2), store/postgres.rs (3)
src/api.rs              the router; api/handlers.rs, extract.rs (bodies, ids), error.rs (the one
                        place errors become responses), observe.rs (request ids, logs), metrics.rs
src/serve.rs            the accept loop: connection timeouts and graceful shutdown (milestone 4)
src/worker.rs           the worker loop; worker/client.rs (the API over HTTP), kinds.rs (job kinds)
src/config.rs           both programs' configuration from the environment (milestone 5)
src/telemetry.rs        JSON logs; src/shutdown.rs: SIGTERM and SIGINT
src/main.rs             `jobq`: configuration, database, migrations, then serve
src/bin/jobq-worker.rs  `jobq-worker`
migrations/             the schema, applied at start-up (the same as the Go reference's)
tests/store.rs          one contract, run against both stores
tests/api.rs            the HTTP API in process, with `oneshot`
tests/serve.rs          graceful shutdown and timeouts over real sockets
```

Unit tests live beside the code they test (`#[cfg(test)] mod tests`); `src/worker/tests.rs` runs the
worker against a fake server on Tokio's paused clock.

## Design notes

These are the decisions a reviewer asks about, with the reason for each. The Go reference makes the
same decisions where the languages agree; where they differ, it says so.

**One package, a library and two binaries.** Both programs share the domain, the configuration
reader and the logging set-up, and the API's types are the worker's wire format. A library crate
with `src/main.rs` and `src/bin/jobq-worker.rs` gives each binary a dozen lines of wiring and keeps
everything testable from `tests/`. A workspace of several crates would buy separate compilation and
enforced boundaries, which a project this size does not need; module privacy (`pub(crate)`,
`pub(super)`) draws the boundaries instead.

**Types that make illegal states unrepresentable.** `State::Running(Lease)` carries the worker and
the lease expiry, and `State::Succeeded { result }` the result, so "a queued job with a worker"
cannot be built; the JSON's nulls fall out of the enum. Every limit in the spec is a type (`QueueName`,
`WorkerId`, `MaxAttempts`, `ClaimLimit`, ...) constructed only through `TryFrom`, which serde uses
too: a request body is validated as it is decoded, and nothing downstream re-checks.

**One error type, mapped in one place.** `jobq::Error` is a `thiserror` enum of what a caller can act
on: `Invalid`, `NotFound`, `NotCancellable`, `LeaseLost`, `IdempotencyConflict`, `Unavailable` (try
again later) and `Internal`. It is `#[non_exhaustive]`, and the two server-side variants hold their
cause as an opaque `source` so that sqlx's error type is not part of the API. `api/error.rs` is the
only place a status code is chosen; a 5xx gets fixed text, and its cause chain rides on the
response to the `observe` middleware, which logs it once, at error level, inside the request's span.
`anyhow` appears only in the two `main`s, for start-up errors. No `unwrap` or `expect` outside tests,
except the `expect`s in `api/metrics.rs` on constant metric names, with the reason and a test.

**The store is a trait with async methods, used generically.** `Store` declares each method as
`fn ... -> impl Future<Output = ...> + Send`, which is what lets the router be generic over the store
(handlers run on any thread), while the implementations write plain `async fn`. Nothing needs
`dyn Store`, so there is no boxing and no `async-trait`. `MemoryStore` is a `HashMap` behind a
`std::sync::Mutex`, never held across an `.await`. `PgStore` locks a row, applies the transition from
`job.rs`, and writes it back, in one transaction, so the rules live in Rust once; the SQL only finds,
locks (`FOR UPDATE SKIP LOCKED` for claims) and saves rows. A claim saves all its jobs with one
`UPDATE ... FROM UNNEST(...)`. `tests/store.rs` defines each contract test once, as a function generic
over `Store`, and a macro instantiates the set for each store.

**Queries are checked at run time.** The SQL goes through `sqlx::query_as` with `FromRow` structs,
not the `query!` macros, so the crate builds without a database and without a `.sqlx` cache to keep
in step; the integration tests run every query against a real Postgres instead. A dozen fixed
queries is the case the track's database lesson gives for this choice; the macros pay off when there
are many queries and many hands changing them.

**`time`, not `chrono`.** Its well-known formats make RFC 3339 a checked format rather than a format
string (`time::serde::rfc3339` on the fields), `OffsetDateTime` is always zone-aware, and it is what
sqlx maps `timestamptz` to with the `time` feature. Every time is cut to microseconds when it is
made, because that is what Postgres stores: what a store returns is then what it saved.

**Metrics with the `prometheus` crate.** It is the Rust port of the Go client the Go reference uses,
so the two read alike (`IntCounterVec`, `HistogramVec`, a `Registry`); its registries are values, so
each router (and each test) counts only its own requests; and with default features off it is small.
It writes the text format the spec names. Labels are route templates, never paths.

**A hand-written accept loop instead of `axum::serve`.** `axum::serve` sets no timeouts on
connections. `serve.rs` is the same loop on hyper with a 5 s header read timeout, which also closes
idle keep-alive connections, a 30 s write timeout (`WriteTimeout`, a small `AsyncWrite` wrapper: a
client that stops reading its response is disconnected), and every connection owned by a `JoinSet`.
Request bodies have a 30 s read timeout (`tower-http`), every database operation has `JOBQ_DB_TIMEOUT_MS` (a Tokio timeout
around the whole operation, the pool's acquire timeout, and the same `statement_timeout` on the
server), and the worker's calls have a 10 s timeout.

**Shutdown, in order.** The server: the signal cancels a `CancellationToken`; the accept loop stops
and drops the listener, so new connections are refused; `/readyz` answers 503 from then on (it
checks the same token); hyper finishes each request in flight and closes its connection; if that
takes longer than `JOBQ_SHUTDOWN_TIMEOUT_MS`, the remaining connection tasks are aborted, which drops
their handlers; then the pool is closed (bounded at 1 s, since a hung database would otherwise hold
it) and the process exits 0. The worker: the signal cancels its token; the claim loop stops (a claim
already sent is awaited, not dropped, so granted jobs are not stranded); running jobs carry on,
heartbeating and reporting as usual, tracked by a `TaskTracker`; past the shutdown timeout a second
token cancels them, and they are dropped without a report, left to their leases.

**Cancellation safety.** Cancellation is drop. Where a future can be dropped mid-way, the comments
say why that is safe: a store operation dropped by its timeout or by an aborted connection drops an
uncommitted `Transaction`, which rolls back (`store/postgres.rs`); a job's handler is dropped when its
lease is lost or the shutdown runs out of time, which handlers are written to allow; a heartbeat
dropped in flight only fails to extend a lease (`worker.rs`); and the claim is never raced against
shutdown, because dropping it after the server granted it would leave its jobs unrun until their
leases expire.

**Logs.** `tracing` with `tracing-subscriber`'s JSON formatter: one object per line on stdout, the
event's fields at the top level, and the request span's `request_id` under `span`. Messages are
constants and values are fields (`job_id`, `status`, `duration_ms`).

**A handler's panic is a 500 like any other.** `CatchPanicLayer` sits inside `observe`, so a panic
becomes a 500 `internal` response that `observe` sees, logs once from its report and counts, with
the access log line as for every request. The report carries the panic's location and backtrace:
the panic hook that `main` installs (`telemetry::install_panic_hook`) keeps them for a panic inside a request's span (instead of Rust's
printout to stderr), and the panic net takes them on the same thread. A panic outside a request goes
to Rust's default hook as before. `tests/panic.rs` checks it all, in a test binary of its own
because it reads a subscriber's output.

## Dependencies

`tokio`, `tokio-util` (`CancellationToken`, `TaskTracker`), `axum` (default features off),
`hyper`/`hyper-util` (the accept loop), `tower`/`tower-http` (body timeout, panic net), `serde`,
`serde_json`, `serde_path_to_error` (error messages that name the member at fault), `sqlx` (Postgres,
Tokio, migrations, rustls), `thiserror`, `anyhow` (the `main`s only), `tracing`,
`tracing-subscriber`, `reqwest` (rustls, no OpenSSL), `uuid`, `time`, `sha2` (idempotency
fingerprints) and `prometheus`. Nothing else: no web framework beyond axum, no ORM.
