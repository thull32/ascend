# Capstones: `jobq`, the same service in Go and in Rust

The tracks "Go, Idiomatically" and "Rust, Idiomatically" each end in a capstone that you build on
your own machine, where the browser's sandbox ends: threads, sockets, a real database, the race
detector and a profiler. Both tracks build the same service, so you can compare the two languages'
idioms on identical requirements, and one test suite checks both.

The service is `jobq`: a durable job queue with an HTTP API, backed by Postgres, and a worker that
claims jobs and runs them, a bounded number at a time. It is small enough to finish and real enough
to need what the tracks teach: types that keep illegal states out, errors mapped to HTTP, transactions
and `FOR UPDATE SKIP LOCKED`, bounded concurrency with cancellation, leases and graceful shutdown,
structured logs and metrics.

```
capstones/
  SPEC.md             the contract: API, semantics, configuration, non-goals. Read it first.
  conformance/        the black-box test suite, milestones 2 to 5, and a load generator (Python)
  docker-compose.yml  Postgres 17 on 127.0.0.1:5440 (user, password and database: jobq)
  go/starter/         where you start, in Go: the layout, signatures and milestone-1 tests
  go/reference/       the answer key, in Go
  rust/starter/       where you start, in Rust
  rust/reference/     the answer key, in Rust
  ci.sh               everything CI checks here
```

## Getting it without the rest of Ascend

You need only this directory. With git 2.25 or later:

```sh
git clone --depth 1 --filter=blob:none --sparse https://github.com/thull32/ascend.git
cd ascend && git sparse-checkout set capstones
```

Each project is self-contained: copy the contents of `capstones/go/starter` (or `rust/starter`) into
a repository of your own and put `SPEC.md`, `conformance/` and `docker-compose.yml` beside them. The
`Makefile` finds the suite and the compose file there, or two directories up as in this repository,
with no editing (`make CONFORMANCE=... COMPOSE_FILE=...` overrides both).

You need Docker (for Postgres), Python 3.11+ (for the suite), and Go 1.27+ or Rust 1.98.1+.

## The milestones

| | Milestone | Checked by |
|---|---|---|
| 1 | **Domain and errors.** The job's state machine, validation, backoff and the error taxonomy, as types and pure functions with no I/O. | the starter's unit tests, which fail until you write the code |
| 2 | **HTTP.** Every endpoint, validation, error mapping, request ids, body limits, on an in-memory store behind a storage interface. | `conformance/m2_http.py` |
| 3 | **Postgres.** Migrations, the store on a real database, transactions, `SKIP LOCKED` claims, idempotency keys, a timeout on every query. | `conformance/m3_store.py` |
| 4 | **The worker.** Bounded concurrency, heartbeats, cancellation, graceful shutdown of both programs. | `conformance/m4_worker.py` |
| 5 | **Production.** Structured logs, metrics, configuration validation, health and readiness, a small container image, then a load test and a profile with a short written finding. | `conformance/m5_production.py`; the image and the write-up are yours |

Start with your language's starter README: it says, per milestone, what to write, how to check it,
and which lessons apply. Look at the reference when a milestone passes, not before: the comparison
teaches most once you have made the decisions yourself.

## Running the checks

```sh
docker compose up -d --wait               # Postgres
cd go/starter                             # or rust/starter
make run                                  # the server, in one terminal
make conformance M=m2                     # milestone 2's checks, in another
```

`conformance/README.md` has the details. `ci.sh` runs everything for both references and starters:
`DATABASE_URL=postgres://jobq:jobq@127.0.0.1:5440/jobq ./ci.sh` (with `psql` on PATH it creates a
database per language; without it, create `jobq_go` and `jobq_rust` first).
