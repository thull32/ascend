# jobq in Go: the reference

A complete implementation of [`SPEC.md`](../../SPEC.md): `jobq`, a durable job queue over HTTP on
Postgres, and `jobq-worker`, which claims jobs and runs them. It passes conformance milestones 2 to 5
and is the answer key for the [starter](../starter/): compare your design with it once yours works,
not before.

## Run it

You need Go 1.27 or later, Docker (for Postgres), Python 3.11+ (for the conformance suite) and a C
compiler (for the race detector).

```sh
make db                      # Postgres 17 on 127.0.0.1:5440 (../../docker-compose.yml)
make run                     # the server on 127.0.0.1:8080, backoff base 20 ms
make worker QUEUE=emails     # in another terminal: a worker on queue "emails"
make conformance M=m3        # in another terminal: milestone 3's checks against the running server
make check                   # gofmt, go vet, staticcheck, go test -race
JOBQ_TEST_DATABASE_URL=postgres://jobq:jobq@127.0.0.1:5440/jobq make test   # the Postgres store's tests too
make image                   # the container image: two static binaries on distroless
```

`make help` lists every target. The server reads its configuration from the environment
(`DATABASE_URL`, `JOBQ_ADDR`, `JOBQ_LOG_LEVEL`, `JOBQ_BACKOFF_SCALE_MS`, `JOBQ_SHUTDOWN_TIMEOUT_MS`,
`JOBQ_DB_TIMEOUT_MS`), as does the worker (`JOBQ_URL`, `JOBQ_QUEUE`, `JOBQ_WORKER_ID`,
`JOBQ_CONCURRENCY`, `JOBQ_LEASE_SECONDS`, `JOBQ_POLL_MS`, `JOBQ_SHUTDOWN_TIMEOUT_MS`,
`JOBQ_LOG_LEVEL`); SPEC.md has the rules.

## Layout

```
go.mod                  one module; staticcheck pinned as a `go tool`
cmd/jobq/               the server's main: configuration, pool, migrations, http.Server, shutdown
cmd/jobq-worker/        the worker's main
internal/job/           milestone 1: the job, its state machine, validation, backoff, errors (no I/O)
internal/api/           the HTTP API over the Store interface (api.go): routes, handlers.go,
                        respond.go (decoding, and the one place errors become responses),
                        observe.go (request ids, access log, metrics)
internal/memstore/      the in-memory Store (milestone 2), and the fake the other tests use
internal/pgstore/       the Postgres Store (milestone 3)
internal/storetest/     one contract, run against both stores
internal/worker/        the worker loop (worker.go), its client of the API, the job kinds
internal/env/           configuration from the environment, every problem reported at once
migrations/             the schema (the same as the Rust reference's), embedded and applied at start-up
```

Tests sit beside the code (`*_test.go`), black-box (`package x_test`) except where they need an
unexported function (`worker/kinds_test.go`, `cmd/jobq/main_test.go`).

## Design notes

These are the decisions a reviewer asks about, with the reason for each. The Rust reference makes
the same decisions where the languages agree; where they differ, both READMEs say so.

**Packages by what they provide, under `internal/`.** One domain package (`job`) that imports
nothing of ours; an `api` package that defines the interface it consumes (`api.Store`, the
"interfaces belong to the consumer" rule); one package per store; a `worker` that knows the API
only over HTTP. Nothing is exported beyond the module, so nothing outside needs a stable API. Names
read from the call site: `job.New`, `job.ErrLeaseLost`, `memstore.New`, `pgstore.Config`.

**The rules live in one place.** `job.Job` has a method per transition, each checking before it
changes anything, so a refused transition leaves the job as it was. Both stores call them: the
memory store under its mutex, the Postgres store between `SELECT ... FOR UPDATE` and an `UPDATE` in
one transaction. The SQL only finds, locks (`FOR UPDATE SKIP LOCKED` for claims) and saves rows; a
claim saves its jobs in one `pgx.Batch`. Go has no sum types, so the "a queued job has no worker"
invariant is kept by the methods and by the schema's `CHECK`s rather than by the type, as the Rust
reference does with `State::Running(Lease)`; zero values (`""`, the zero `time.Time`) stand for
"does not apply", and `api` turns them into JSON nulls at the edge (`jobJSON`).

**Errors designed for their consumer.** Sentinels for what a caller acts on (`job.ErrNotFound`,
`ErrNotCancellable`, `ErrLeaseLost`, `ErrIdempotencyConflict`), one type for bad input
(`*job.ValidationError`, which names the member at fault), and anything else is the server's fault.
Stores wrap with `%w` and add what they were doing; nothing logs an error it returns.
`api.Server.writeError` is the only place a status is chosen (`errors.Is`, `errors.AsType`): a
deadline from the database is 503, anything unexpected 500 with fixed text, and only there is the
detail logged, once, at level error, under the request's id.

**Strict request decoding with `encoding/json/v2`.** Its defaults are what the spec asks for: member
names match case-sensitively, a duplicate name is an error, trailing data is an error; with
`RejectUnknownMembers` an unknown member is too. Optional members decode into pointers, so "absent"
and "zero" differ. The body is read whole (it is at most 64 KiB) because the idempotency fingerprint
is the SHA-256 of its bytes. Responses still use `encoding/json`, whose v1 API is implemented on v2
in Go 1.27.

**The store contract is a test package.** `storetest.Run` is one table of subtests that both stores'
tests call, so the in-memory fake cannot drift from Postgres; it includes concurrent claims that must
neither share a job nor come back short, and concurrent enqueues with one idempotency key.

**The clock and its precision.** Every operation reads the server's clock once, cut to microseconds
(Postgres's precision), so "lease ends at updated_at + lease" holds exactly and both stores agree.
Ids are UUIDv7 from the standard library's `uuid` package (Go 1.27): time-ordered, so new rows land
at the end of the primary key's index.

**Timeouts everywhere.** Each store operation runs under `JOBQ_DB_TIMEOUT_MS`, which also bounds
connecting; the `http.Server` has header, read, write and idle timeouts; the worker's calls have
10 s each; migrations have a minute.

**Shutdown, in order.** The server: `signal.NotifyContext` cancels the context; `BeginShutdown`
makes `/readyz` answer 503; `http.Server.Shutdown` closes the listener and waits for requests in
flight, up to `JOBQ_SHUTDOWN_TIMEOUT_MS`; past it, the handlers' base context is cancelled (so their
queries give up their connections) and the connections are closed; then the pool is closed, bounded
at 1 s because pgx spends up to 15 s cancelling a query on a hung database; the process exits 0. The
worker: cancelling its context stops the claim loop (a claim already sent completes, so granted jobs
are not stranded); running jobs carry on with their own context, heartbeating and reporting as
usual; draining is acquiring every slot of the semaphore, bounded by the shutdown timeout, past which
the jobs' context is cancelled and they are left to their leases.

**Every goroutine has an owner.** The server's `Serve` goroutine is joined through a channel; each
job's goroutine is started with `sync.WaitGroup.Go` and joined after the drain; each job's heartbeat
goroutine is joined before the job reports. The only goroutine left behind is the one closing the
pool when that times out, at exit, on purpose.

**Bounded concurrency with a weighted semaphore.** `golang.org/x/sync/semaphore` holds one slot per
running job and per job being claimed: the loop takes one slot (blocking), then every other free one
without blocking, and claims that many. `errgroup.SetLimit` does not fit: a job's failure is reported
to the server, not a reason to cancel the others.

**Logs and metrics.** `log/slog`'s JSON handler on stdout, wrapped so that every record logged with a
request's context carries its `request_id`. Metrics with `prometheus/client_golang` on a registry of
the Server's own rather than the global one, so each Server (each test) counts only its own
requests; route labels come from `r.Pattern`, the template the mux matched, never the path.

**A handler's panic is a 500 like any other.** `observe` recovers it (`serve`), answers 500 `internal`
with the fixed message, logs it once through `writeError` with its value and stack, and then writes
the access log line and counts the request, as for every request. net/http would recover it anyway,
but only to drop the connection with a line on its own logger. Two panics are left alone: a
handler's own `http.ErrAbortHandler`, a request to drop the connection, is passed on; and a panic
after the response has started cannot become a 500, so the request is logged and the connection
dropped the same way.

## Dependencies

The standard library, plus `github.com/jackc/pgx/v5` (with `pgxpool`), `golang.org/x/sync`
(`semaphore`), `github.com/prometheus/client_golang`, and in tests `github.com/google/go-cmp`.
Staticcheck is pinned in `go.mod` as a tool (`go tool staticcheck`). No web framework, no ORM, no
assertion library. Queries are written by hand: a dozen fixed statements in one file do not repay
`sqlc`'s generator and its configuration, though a larger store would.
