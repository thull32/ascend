# jobq in Go: the starter

You build `jobq`, the service [`SPEC.md`](../../SPEC.md) describes: a durable job queue over HTTP on
Postgres (`jobq`), and a worker that claims and runs its jobs (`jobq-worker`). This project is the
skeleton of it, laid out the way the [reference](../reference/) is: every package, type and
signature you need to start is here, with a doc comment that says what it is for, and every body is a
`panic("TODO(milestone N): ...")` that says what belongs there. Work through the milestones in order;
each one ends with checks that tell you it is done. Compare with the reference when a milestone
passes, not before.

You need Go 1.27 or later (the code uses the standard library's `uuid` package and `encoding/json/v2`,
both new in 1.27), Docker (for Postgres, from milestone 3) and Python 3.11+ (for the conformance
suite). The race detector (`make test`) needs cgo, so a C compiler. `make help` lists the targets.

The starter compiles and passes `make lint` as it is, thanks to `staticcheck.conf`, which switches off
the three checks that unwritten code trips. Delete it when the last `TODO` is gone. `go.mod` requires
what the starter imports (pgx, go-cmp, and staticcheck as a `go tool`). When you first import another
module, `go get` it as the build error says: `golang.org/x/sync` at milestone 4 and
`github.com/prometheus/client_golang` at milestone 5.

Each milestone's checks need only that milestone's work and the earlier ones'. They do start your
programs with environment variables, though, so read each variable as you reach it, plainly
(with the `getenv` that `main` hands `run`, and SPEC.md's default); milestone 5 gathers them into package `env`, validates them
and reports bad values:

| From milestone | Server | Worker |
|---|---|---|
| 2 | `JOBQ_ADDR`, `JOBQ_BACKOFF_SCALE_MS` (the suite expects 20; `make run` sets it) | |
| 3 | `DATABASE_URL`, `JOBQ_DB_TIMEOUT_MS` | |
| 4 | `JOBQ_SHUTDOWN_TIMEOUT_MS` | `JOBQ_URL`, `JOBQ_QUEUE`, `JOBQ_WORKER_ID`, `JOBQ_CONCURRENCY`, `JOBQ_LEASE_SECONDS`, `JOBQ_POLL_MS`, `JOBQ_SHUTDOWN_TIMEOUT_MS` |
| 5 | `JOBQ_LOG_LEVEL`; every variable validated | `JOBQ_LOG_LEVEL`; every variable validated |

The lessons named below are those of the track "Go, Idiomatically", by module and lesson.

## Layout

```
cmd/jobq/              the server's main: configuration, wiring, shutdown
cmd/jobq-worker/       the worker's main
internal/job/          milestone 1: the job, its state machine, validation, backoff, errors (no I/O)
internal/api/          the HTTP API over a Store (the interface in api.go): routes, handlers,
                       request decoding and the one place errors become responses (respond.go),
                       request ids, logs and metrics (observe.go)
internal/memstore/     the in-memory Store (milestone 2), also the fake for tests
internal/pgstore/      the Postgres Store (milestone 3)
internal/storetest/    one contract test, run against both stores
internal/worker/       the worker loop, its HTTP client and the job kinds (milestone 4)
internal/env/          configuration from the environment, every problem reported at once (milestone 5)
migrations/            the schema, embedded and applied at start-up (milestone 3)
```

## Milestone 1: domain and errors

Write the job's state machine, the validation of every value a client chooses, the backoff and the
errors, as types and pure functions with no I/O.

- `internal/job/job.go`: `New`, the readiness checks, the transitions (`Claim`, `Expire`,
  `Heartbeat`, `Complete`, `Fail`, `Cancel`), `ClaimOrder`, `Stats.Add`, `State.Terminal`.
- `internal/job/rules.go`: `Backoff`, `Spec.Validate` and the other validators, and
  `ValidationError.Error`. The sentinel errors are given, since the tests match on them; check them
  against SPEC.md's error table.

A transition that refuses (it returns an error) must leave the job exactly as it was: the stores rely
on it.

Done when `go test ./internal/job/` passes. A panicking test stops the test binary, so at first you
see one failure at a time; `go test -run TestBackoff ./internal/job/` runs one test.

Lessons: The Go way (`zero-values-and-composite-types`, `methods-and-interfaces`); Errors and types
(`errors-are-values`, `designing-types`, `generics-in-practice`); Testing and tooling
(`table-driven-tests`).

## Milestone 2: HTTP

Every endpoint, with validation, the error format, request ids and the body limit, on a store in
memory.

- `internal/memstore/memstore.go`: `Store`, one mutex around a map, applying package job's rules.
- `internal/api/`: the routes (`ServeMux` method-and-wildcard patterns, plus the patterns that turn
  an unknown path or method into the API's 404 and 405), the handlers, `readJSON` (415, 413, then
  400, in SPEC.md's order), `writeError`, and the request id half of `observe`.
- `cmd/jobq/main.go`: serve `api.New(memstore.New(...), logger)` on `JOBQ_ADDR` (default
  `127.0.0.1:8080`) with an `http.Server`. (SPEC.md makes `DATABASE_URL` required; at this
  milestone, ignore it.)

Done when `make run` in one terminal and `make conformance M=m2` in another pass, and so does
`go test ./...`. Write handler tests of your own with `httptest` as you go: they are faster than the
suite. (`go test ./...` is green at this milestone because the store contract that
`memstore_test.go` runs is still a stub that skips, saying so under `go test -v`; you write it in
milestone 3, and from then on it checks your memory store too.)

Lessons: Building services: the standard library first (`net-http-done-right`, `json-and-apis`,
`structure-and-dependency-injection`); Errors and types (`errors-are-values`); The Go way
(`methods-and-interfaces`, `packages-and-naming`); Concurrency the Go way (`sharing-memory-safely`);
Testing and tooling (`testing-with-dependencies`).

## Milestone 3: Postgres

The same API on a real database: migrations, transactions, `FOR UPDATE SKIP LOCKED` claims,
idempotency keys that hold under concurrency, a timeout on every query.

- `migrations/0001_create_jobs.sql`: the schema (its comment lists what it must hold), and
  `migrations.Apply`.
- `internal/pgstore/pgstore.go`: `Store`, on `pgxpool`.
- `internal/storetest/storetest.go`: the contract both stores must keep, as subtests, in place of
  the stub's `t.Skip`; the stores' test files already call `storetest.Run` (the Postgres one only
  when `JOBQ_TEST_DATABASE_URL` is set). Expect it to find bugs in your memory store as well.
- `cmd/jobq/main.go`: connect and migrate before listening; `DATABASE_URL` is required from now on.

Done when `make db`, `make run`, `make conformance M=m3` and `JOBQ_TEST_DATABASE_URL=... make test`
pass.

Lessons: Building services: the standard library first (`databases-with-database-sql-pgx-and-sqlc`);
Concurrency the Go way (`context-and-cancellation`); Testing and tooling
(`testing-with-dependencies`); Performance and production (`shipping-go-binaries`, for `go:embed`).

## Milestone 4: the worker, and graceful shutdown

The worker, with bounded concurrency, heartbeats, cancellation and a graceful shutdown, and the
server's graceful shutdown.

- `internal/worker/`: `Worker.Run` (claim as many jobs as there are free slots, heartbeat each at a
  third of its lease, drain on cancellation), the client, the job kinds; `cmd/jobq-worker/main.go`.
- `cmd/jobq/main.go`: on SIGTERM or SIGINT stop accepting, report not ready (`BeginShutdown`),
  finish requests in flight for up to the shutdown timeout, exit 0; a timeout on every inbound
  operation (`http.Server`'s fields).

Done when `make conformance M=m4` passes and `make test` is clean under the race detector. Test the
worker against the real API on a `memstore` behind `httptest.NewServer`: a fake server would only
test the fake. Every goroutine you start needs an owner and a way to stop; the tests will hang or
leak if one has neither.

Lessons: Concurrency the Go way (`goroutine-lifetimes`, `channels-and-select`,
`context-and-cancellation`, `errgroup-and-bounded-parallelism`, `concurrency-in-production`);
Building services: the standard library first (`net-http-done-right`).

## Milestone 5: production

Structured logs, metrics, configuration validation, health and readiness, a small image, then a load
test and a profile.

- `internal/env/env.go`, and both mains: every variable read and validated at start-up, every
  problem reported at once.
- `log/slog`'s JSON handler on stdout; `requestIDHandler` in `observe.go` puts the request id on
  every record logged with the request's context; 5xx logged once, at level error. A handler's
  panic is one of those 5xx: `observe` recovers it and answers 500 `internal`, logs it once with
  its value and stack, and still writes the access log line and counts the request.
- Metrics with `github.com/prometheus/client_golang` on a registry of the Server's own, and
  `GET /metrics`; route labels are templates (`r.Pattern`), never paths.
- `Dockerfile`: already written; check that `make image` builds and runs.
- A load test (`../../conformance/load.py`, or your own) and a CPU profile of the server under it,
  with a short written finding: where the time goes, and what you would change.

Done when `make conformance M=m5` passes and `make lint` is clean without `staticcheck.conf`.

Lessons: Building services: the standard library first (`configuration-logging-and-observability`);
Testing and tooling (`fuzzing-benchmarks-and-profiling`, `vet-staticcheck-and-ci`); Performance and
production (`memory-and-the-garbage-collector`, `shipping-go-binaries`,
`reading-and-reviewing-go`).
