---
slug: the-brief
title: "The brief: jobq, a job queue built to a contract"
description: What the capstone builds and why a job queue on Postgres is the right size of hard, a tour of the contract (states, leases, retries, idempotency keys, endpoints, errors), setting up your own repository from the public starter, the conformance suite run against the reference and against the untouched starter, the five milestones, how to use the reference, and what done means.
minutes: 25
difficulty: hard
tags: [go, golang, capstone, job-queue, postgres, http-api, conformance-testing, leases, idempotency]
---
Every exercise in this track ran in a sandbox: one processor, no race detector, no sockets that leave the test, no database. That was enough to judge whether a goroutine stops, whether an error keeps its cause, whether an interface is the right size. It cannot judge a service. Whether two workers can be handed the same job, whether a server drains its requests before it exits, whether a hung database turns into a 503 within five seconds or a goroutine leak within five minutes: those questions need real threads, a real Postgres and a real process receiving a real `SIGTERM`. The capstone is where they get answered, on your machine.

You will build `jobq`: a durable job queue with an HTTP API, backed by Postgres, and a worker that claims jobs and runs them. The contract is written down once, in a specification. A conformance suite written in Python, which knows nothing about Go, checks your programs against it from the outside: it speaks HTTP, starts your binaries, sends them signals and reads their logs. A reference implementation sits beside the starter, written to the standard this track has taught. You build first, then argue with it.

This lesson is the brief: what the service is, the contract in one pass, how to set up your own repository, what the suite says on day one, and how the five milestones and the reference fit together.

## Why a job queue

A job queue looks small. Clients put JSON payloads on named queues; workers take them, run them and report back. But to do that correctly it needs nearly every hard part of a production service, and nothing that is only scenery:

- **A state machine** that must refuse invalid transitions: a job that succeeded cannot be cancelled, and a worker that lost its lease cannot complete the job.
- **An HTTP contract** with precise errors: a status and a stable code for each failure, in a fixed order when a request has several problems.
- **Transactions and concurrent claims**: two workers asking at the same moment must never get the same job, and neither may wait for the other.
- **Leases and retries**: a worker that dies holding a job loses it when its lease expires, and a failed job comes back after an exponential backoff.
- **Graceful shutdown** of two programs: the server drains in-flight requests, the worker finishes or abandons its jobs in order.
- **Observability** that someone on call could use: JSON logs with request ids, metrics with bounded labels.

A queue on Postgres is also a real design, not a teaching toy. Teams run it in production because the jobs live in the same database as the data they act on, so enqueueing a job can commit in the same transaction as the order that caused it, and there is no second system to operate. River does this for Go on pgx, Oban for Elixir, and Rails 8 made Solid Queue, which lives in the application's database, its default queue backend. The mechanism that makes it work is `FOR UPDATE SKIP LOCKED`: [MVCC and locking](/learn/databases/relational-fundamentals/mvcc-and-locking) measured sixteen workers claiming 5,807 jobs a second with it and 390 without, because without it every worker queues on the same row lock. The same lesson names where it stops being the right design. A queue table is pure churn, every job an insert and several updates, so it bloats as soon as a long transaction pins the vacuum horizon. Throughput tops out in the thousands of jobs a second per table. And when many independent consumers need the same events, or producers and consumers belong to different teams and databases, a broker or a log fits better: [queues and async processing](/learn/system-design/building-blocks/queues-and-async-processing) compares SQS, RabbitMQ and Kafka on the guarantees they actually give.

## The contract, in one pass

The specification is [`capstones/SPEC.md`](https://github.com/thull32/ascend/blob/main/capstones/SPEC.md). Read all of it before milestone 2; it is about 450 lines, and every sentence with "must" in it is a test. What follows is the orientation you need to read it quickly.

### A job's life

```mermaid
stateDiagram-v2
    [*] --> queued: enqueue
    queued --> running: claim
    queued --> cancelled: cancel
    running --> succeeded: complete
    running --> queued: fail with attempts left, after a backoff
    running --> dead: fail without retry, or out of attempts
    running --> running: claimed again after the lease expired
    running --> dead: lease expired on the last attempt
    succeeded --> [*]
    dead --> [*]
    cancelled --> [*]
```

Three of the five states are terminal: nothing moves a job out of `succeeded`, `dead` or `cancelled`. Every hand-over to a worker is an attempt, counted in `attempt`, and `max_attempts` bounds them.

### Leases and heartbeats

A claim hands a job to a worker under a lease: the job is `running`, `worker` names the holder, and `lease_expires_at` says until when. The worker extends the lease with heartbeats and ends it with `complete` or `fail`. Only the holder of a live lease may do any of the three; anyone else gets `409 lease_lost`, and so does the holder itself once `now` has reached `lease_expires_at`, even if nobody else has claimed the job yet.

Expiry is lazy. No background process sweeps for dead workers. A `running` job whose lease has expired still reads as `running`, and the next claim on its queue deals with it: if it has attempts left, the claim takes it back and hands it out again with `last_error` set to `"lease expired"`; if it has none, the claim moves it to `dead`. This keeps the server stateless between requests, and it is why a claim is the most complicated operation in the service.

The consequence is in the specification's non-goals: delivery is at least once. A worker can finish the work and crash before `complete` arrives, or pause for longer than its lease while another worker runs the same job. Handlers must be idempotent, which [idempotency and retries](/learn/system-design/building-blocks/idempotency-and-retries) covers in depth.

### Retries with backoff

A `fail` with attempts left puts the job back in `queued` with `run_at` pushed into the future: `backoff(n) = min(2^(n-1), 300) × base`, where `n` is the attempt that just failed and `base` comes from `JOBQ_BACKOFF_SCALE_MS`. There is no jitter, on purpose, so the suite can check the delay to the microsecond: it starts your server with a 20 ms base and expects 20, 40, 80 ms. In production you would add jitter, and the milestone-1 lesson discusses what that would cost here.

### Idempotency keys

`POST /v1/queues/{queue}/jobs` may carry an `Idempotency-Key` header. The first request with a key creates the job and remembers the SHA-256 of the body's exact bytes. A later request with the same key and the same bytes creates nothing and returns the job as it is now, with 200. Different bytes, even differing only in whitespace, is `409 idempotency_conflict`. Keys are scoped to the queue, and the guarantee holds under concurrency: of many simultaneous requests with one key and one body, exactly one gets 201.

### The endpoints

| Method and path | Does | Answers |
|---|---|---|
| `POST /v1/queues/{queue}/jobs` | Enqueue, optionally with an `Idempotency-Key` | 201 and `Location`; 200 for a replay |
| `GET /v1/jobs/{id}` | Read a job as stored | 200 |
| `DELETE /v1/jobs/{id}` | Cancel a queued job | 200; 409 `not_cancellable` otherwise |
| `POST /v1/queues/{queue}/claim` | Bury expired last attempts, then lease up to `limit` ready jobs | 200 `{"jobs": [...]}`, never `null` |
| `POST /v1/jobs/{id}/heartbeat` | Extend a live lease from now | 200; 409 `lease_lost` |
| `POST /v1/jobs/{id}/complete` | Succeed, with an optional `result` | 200; 409 `lease_lost` |
| `POST /v1/jobs/{id}/fail` | Retry after a backoff, or die | 200; 409 `lease_lost` |
| `GET /v1/queues/{queue}/stats` | Count the queue's jobs by state | 200, all five states present |
| `GET /healthz`, `GET /readyz` | Process up; database answering and not shutting down | 200; `/readyz` 503 when not ready |
| `GET /metrics` | Prometheus text format (milestone 5) | 200 |

### Errors

Every error has one shape, `{"error": {"code": "not_found", "message": "…"}}`. The `code` is the contract and the message is for humans. Two rules in the error table shape the whole HTTP layer. A 500 or 503 never carries the underlying error's text, which goes to the log instead. And when a request has several problems, the first in the order 415, 413, 400, 404, 409 is the one reported: a `complete` for a job that does not exist, with a body missing `worker`, is 400, not 404. That order is a design decision you will make in milestone 2, and the suite checks it.

## Getting set up

You need four things on your machine:

- **Go 1.27 or later.** The starter uses two standard-library packages that are new in 1.27, `uuid` and `encoding/json/v2`, so an older toolchain fails to build it.
- **A C compiler**, because `make test` runs the race detector, which needs cgo.
- **Docker**, for Postgres 17 from the compose file, from milestone 3 on.
- **Python 3.11 or later**, for the conformance suite. It uses the standard library only; there is nothing to `pip install`.

Get the code without the rest of Ascend, with a sparse clone (git 2.25 or later), then make a repository of your own from the starter, the specification, the suite and the compose file:

```bash
git clone --depth 1 --filter=blob:none --sparse https://github.com/thull32/ascend.git
cd ascend && git sparse-checkout set capstones && cd ..

mkdir jobq && cd jobq && git init -q
cp -R ../ascend/capstones/go/starter/. .
cp -R ../ascend/capstones/SPEC.md ../ascend/capstones/conformance ../ascend/capstones/docker-compose.yml .
echo '__pycache__/' >> .gitignore
git add -A && git commit -qm "Start jobq from the Go starter"
```

Nothing needs editing. The starter's `Makefile` looks for `conformance/` and `docker-compose.yml` beside itself first, and only then two directories up, where they sit in Ascend's repository; `make CONFORMANCE=… COMPOSE_FILE=…` overrides either. The `.gitignore` line keeps the bytecode that Python writes into `conformance/` out of your commits. Keep the `ascend` clone: the reference lives in it, and you will read it after every milestone.

Then start Postgres with `make db` (Postgres 17 on `127.0.0.1:5440`, user, password and database all `jobq`; nothing needs it until milestone 3) and check that the toolchain and the linters are happy with the starter as it is:

```text
$ make help
  help         list the targets
  build        build both programs into bin/
  test         unit tests with the race detector; the Postgres store's too if JOBQ_TEST_DATABASE_URL is exported
  lint         gofmt, go vet and staticcheck
  …
  db           start Postgres from docker-compose.yml
  conformance  run conformance milestone M (m2..m5) against the server `make run` started
  image        build the container image, tagged jobq-go
  clean        remove build output
$ make lint
go vet ./...
go tool staticcheck ./...
```

Staticcheck is pinned in `go.mod` as a tool, so `go tool staticcheck` needs no separate install and everyone on the project runs the same version. The starter passes `make lint` only because `staticcheck.conf` switches off three checks that unwritten code trips (unused helpers, and values that "are never used" after a call staticcheck knows always panics); delete that file when the last `TODO` is gone. `go.mod` requires what the starter imports (pgx, go-cmp and staticcheck); when your code first imports `golang.org/x/sync` (milestone 4) or the Prometheus client (milestone 5), `go get` it as the build error tells you. The starter's `README.md` also has a table of the environment variables each milestone must read, because the suite starts your programs with them.

## First contact

### The reference: what green looks like

In the clone, the reference has the same `Makefile` targets. Start it in one terminal with `make run` and run the suite from another. On this lesson's machine (a 32-thread Ryzen 9 9950X3D under WSL2, shared with other work, Go 1.27.5, Python 3.14) the database was a different Postgres, so every command also carried `DATABASE_URL=…` and `JOBQ_ADDR=127.0.0.1:18500`; on yours, with `make db` running, the defaults are right. Trimmed:

```text
$ cd ascend/capstones/go/reference
$ make run
go build -o bin/ ./cmd/...
DATABASE_URL='postgres://…' JOBQ_ADDR='127.0.0.1:18500' JOBQ_BACKOFF_SCALE_MS=20 …/reference/bin/jobq
{"time":"2026-12-13T07:14:46.598797586-08:00","level":"INFO","msg":"listening","addr":"127.0.0.1:18500"}
```

```text
$ make conformance M=m2
…
test_last_error_survives_success (m2_http.BackoffTest.test_last_error_survives_success) ... ok
test_retry_backs_off_exponentially (m2_http.BackoffTest.test_retry_backs_off_exponentially) ... ok
test_body_limit_is_64_kib (m2_http.BodyTest.test_body_limit_is_64_kib) ... ok
…
----------------------------------------------------------------------
Ran 52 tests in 3.000s

OK
```

The four milestone files, one after another against the same server, took 3.2 s (m2, 52 tests), 9.6 s (m3, 8 tests), 12.0 s (m4, 16 tests) and 1.8 s (m5, 9 tests): 85 tests in under half a minute, which is short enough to run after every change. Milestones 3 to 5 start servers and workers of their own (from the binaries in `bin/`, which `make conformance` builds first), stop them with signals, and put a TCP proxy between them and Postgres to make the database hang. A `SIGTERM` to the server you started yourself then gives the shutdown you will build in milestone 4:

```text
{"time":"2026-12-13T07:16:04.259411715-08:00","level":"INFO","msg":"shutting down","cause":"terminated signal received","timeout":"10s"}
{"time":"2026-12-13T07:16:04.259468195-08:00","level":"INFO","msg":"stopped"}
```

### The starter: where you begin

Every function body in the starter is a `panic("TODO(milestone N): …")` that says what belongs there. Milestone 1's tests fail at the first one:

```text
$ go test ./internal/job/
--- FAIL: TestNew (0.00s)
    --- FAIL: TestNew/run_at_defaults_to_now (0.00s)
panic: TODO(milestone 1): a queued job, created and updated now [recovered, repanicked]

goroutine 34 [running]:
…
example.com/jobq/internal/job.New(...)
	…/jobq/internal/job/job.go:63
…
FAIL	example.com/jobq/internal/job	0.005s
FAIL
```

The server does not get as far as listening:

```text
$ make run
go build -o bin/ ./cmd/...
DATABASE_URL='postgres://…' JOBQ_ADDR='127.0.0.1:18500' JOBQ_BACKOFF_SCALE_MS=20 …/jobq/bin/jobq
panic: TODO(milestone 2)

goroutine 1 [running]:
main.run(...)
	…/jobq/cmd/jobq/main.go:33
…
make: *** [Makefile:40: run] Error 2
```

So the suite has nothing to talk to, and says so once, at module set-up, before any test runs:

```text
$ make conformance M=m2
…
setUpModule (m2_http) ... ERROR

======================================================================
ERROR: setUpModule (m2_http)
----------------------------------------------------------------------
Traceback (most recent call last):
  File "…/jobq/conformance/harness.py", line 286, in setUpModule
    raise AssertionError(_server_problem)
AssertionError: no jobq server answers at JOBQ_URL=http://127.0.0.1:18500 (TimeoutError: timed out).
The suite tests a running server: start yours first, with JOBQ_BACKOFF_SCALE_MS=20 (in your project, `make run` in another terminal), or set JOBQ_URL to where it listens. If it was started and is not listening, it may have exited at start-up: look at its output.

----------------------------------------------------------------------
Ran 0 tests in 2.007s

FAILED (errors=1)
make: *** [Makefile:49: conformance] Error 1
```

Read the one error, not the traceback: it names the URL it tried, what to start and where to look if the server died at start-up, as yours just did. (On this machine the connection timed out after two seconds; on most it is refused at once, and the message says so.) The run fails and `make` exits non-zero, so a script cannot mistake it for a pass.

The suite does skip in one honest case. Tests that start servers of their own (milestones 3 to 5) need `JOBQ_SERVER_CMD`, `JOBQ_WORKER_CMD` or `DATABASE_URL`, and if you run a file by hand without them, they skip and the run ends with a summary per variable. Run against the reference with only `JOBQ_URL` set, `python3 -m unittest m3_store` printed `Ran 8 tests … OK (skipped=4)`, then:

```text
jobq conformance: tests were SKIPPED because these variables are not set:
  DATABASE_URL, the Postgres URL for the servers the suite starts itself: needed by 4 tests, e.g. m3_store.DatabaseTimeoutTest.test_a_hung_database_is_503_within_the_timeout
  JOBQ_SERVER_CMD, the command that starts your server, a built binary: needed by 4 tests, e.g. m3_store.DatabaseTimeoutTest.test_a_hung_database_is_503_within_the_timeout
Set them to run those tests (see README.md); JOBQ_REQUIRE_ALL=1 makes a missing one fail.
```

Half of milestone 3 went unchecked behind an `OK`. With `JOBQ_REQUIRE_ALL=1` the same run is `FAILED (failures=4)`, each failure naming the variables it needs. `make conformance` sets all of them, so nothing skips there; set `JOBQ_REQUIRE_ALL=1` in any script or CI job that runs the suite another way.

## The five milestones

| | Adds | Checked by | Draws on | Estimate |
|---|---|---|---|---|
| 1. [Domain and errors](/learn/go/capstone/domain-and-errors) | The job, its transitions, validation, backoff and the error taxonomy, as types and pure functions with no I/O | `go test ./internal/job/` (the starter's own tests) | The Go way; Errors and types; Testing and tooling | 3 to 5 hours |
| 2. [The HTTP API](/learn/go/capstone/the-http-api) | Every endpoint, strict decoding, one error mapping, request ids, on an in-memory store behind an interface | `make conformance M=m2`, and your own `httptest` tests | Services in Go; Errors and types; Testing and tooling | 8 to 12 hours |
| 3. [The Postgres store](/learn/go/capstone/the-postgres-store) | Migrations, transactions, `SKIP LOCKED` claims, idempotency under concurrency, a timeout on every query | `make conformance M=m3`, and the store contract against a real database | Services in Go; Concurrency; Testing and tooling | 8 to 12 hours |
| 4. [The worker and shutdown](/learn/go/capstone/the-worker-and-shutdown) | Bounded concurrency, heartbeats, cancellation, graceful shutdown of both programs | `make conformance M=m4`, and `make test` clean under the race detector | Concurrency; Services in Go | 8 to 12 hours |
| 5. [Production readiness](/learn/go/capstone/production-readiness) | Configuration, JSON logs, metrics, health and readiness, a small image, a load test and a profile | `make conformance M=m5`; the image and the profiling note are yours | Services in Go; Testing and tooling; Performance and production | 6 to 10 hours |

The estimates are estimates: they assume you have done this track's lessons and write the tests as you go, and they will be wrong in both directions. The order matters more than the hours. Milestone 1 has no I/O at all, so every rule of the state machine is settled and tested before an HTTP request or a SQL statement depends on it. Milestone 2 puts the whole API on an in-memory store, so the contract is right before Postgres makes everything slower to test. Milestones 3 and 4 add the two places where concurrency bites, one at a time. Milestone 5 makes the result operable. Each milestone lesson names the lessons of this track that taught its idioms; the starter's `README.md` lists them too.

## How to use the reference

The reference in `capstones/go/reference` passes every check, and its `README.md` gives the reason for each design decision. It is one good answer, not the answer. Use it like this:

1. **Build the milestone first.** Read the specification and the milestone's lesson up to its "Build it first" line, write the code and its tests, and get the checks green. Getting stuck for an hour is part of it; getting stuck for a day is a reason to read the one function you are stuck on, not the package.
2. **Then compare, difference by difference.** Diff your package against the reference's (`git diff --no-index` works across repositories), and write down every difference that is not a name.
3. **Decide which side is right, and say why.** Some differences will be mistakes of yours the suite did not catch: a lock held across a call that could block, an error matched with `==`. Some will be choices where you can defend yours. The milestone lessons point out where a competent engineer could choose differently and what it would cost. Change your code only when you are convinced, not because the reference did it.

What you lose by reading first is the decision. Most of what this capstone teaches is in the moment where you choose, say, where invalid transitions are refused, and later see what the other choice would have cost.

## What done means

For each milestone, and for the whole:

- **The checks pass ten times in a row**, not once. A concurrency bug that fails one run in five is a bug. With your server running: `for i in $(seq 10); do make conformance M=m4 || break; done`. Against the reference, ten runs of m2 back to back took 33 seconds, every one `Ran 52 tests` and `OK`.
- **The linters are clean at the strict setting**: `make lint` with `staticcheck.conf` deleted, and `make test`, which runs every test with `-race`. The reference is clean at both.
- **A written note per milestone**, a paragraph or two in your repository: what you would change next time, which difference from the reference you kept and why, and anything you learnt that the lesson did not say. Milestone 5 adds a profiling note with one finding. Writing it is how a reviewer's comments become your own judgement, and it is the part of the capstone you could show someone.

## One contract, two idioms

The Rust track ends in the same service: the same `SPEC.md`, the same suite, the same database schema. The differences are where the two languages' idioms differ. Rust's reference makes "a queued job with a worker" impossible to construct, because its job state is an enum whose `Running` variant carries the lease; Go's keeps that invariant in methods and in zero values that mean "does not apply". Rust has one error enum that every layer returns and one `match` that maps it to HTTP; Go has sentinel errors, one error type for bad input, and an `errors.Is` chain at the boundary. Rust decodes and validates a request body in one step, because its types refuse invalid values as serde builds them; Go decodes strictly with `encoding/json/v2` and validates afterwards. If you know both languages, read [the Rust track's version of this brief](/learn/rust/capstone/the-brief) and keep both references open as you review: each milestone lesson ends with one concrete contrast.

## Senior signals

- You treat a written contract and an outside-in test suite as the definition of done, and you build the domain rules before the transport that exposes them.
- You can say why a job queue on Postgres is a sound design for jobs that live with their data, and name where it stops: table churn and bloat, thousands of jobs a second per table, many independent consumers.
- You know that at-least-once delivery is a property of the system, not a bug to fix in the queue, and you design handlers to be idempotent.
- You read a passing test run for what it ran: an `OK` with skips checked less than it says, so you make missing configuration a failure (`JOBQ_REQUIRE_ALL=1`) wherever a script runs the checks.
- You compare your design with a reference difference by difference and keep the choices you can defend, rather than copying it or ignoring it.

## Check yourself

```quiz
- q: >-
    A CI job runs `python3 -m unittest m3_store` against your server with only `JOBQ_URL` set, and treats a zero exit status as success. It is green, and the log ends with `OK (skipped=4)` and a summary naming `DATABASE_URL` and `JOBQ_SERVER_CMD`. What should change?
  options: ["Nothing: an exit status of zero means every check of the milestone passed", "Nothing: skipped tests are the ones that do not apply to this server", "Raise the suite's timeout, since tests skip when the server is slow", "Set the variables and `JOBQ_REQUIRE_ALL=1`: half the file did not run"]
  answer: 3
  explanation: >-
    Tests that start servers of their own skip when the command or the database URL is missing, and unittest counts a run with skips as OK. The summary says which variables are missing and how many tests need them; here four of m3's eight tests, including the hung-database and SKIP LOCKED checks, never ran. Set the variables, and set JOBQ_REQUIRE_ALL=1 so that a missing one fails the job; make conformance sets them all. A server that is not reachable is a different case: the suite fails at module set-up with one error.
- q: >-
    A colleague reads GET /v1/jobs/{id} for a job whose worker crashed an hour ago. It still says `running`, with a `lease_expires_at` in the past. They file a bug: "expired jobs are never cleaned up". What is the right answer in review?
  options: ["It is a bug: GET should apply the expiry before answering, so it reads queued", "It is the contract: an expired job stays running until an operator cancels it", "It is the contract: the next claim on the queue takes the job back or buries it", "It is a bug: the server needs a background sweeper that expires leases every second"]
  answer: 2
  explanation: >-
    Expiry is lazy by design. A claim on the job's queue first buries running jobs whose lease expired on their last attempt, then hands out expired jobs that have attempts left, recording last_error "lease expired". Doing it on GET would make a read change state; a sweeper adds a process the specification does not need. Cancel only works on queued jobs, so an operator could not cancel it anyway.
- q: >-
    A worker sends `complete` for a job and gets `409 lease_lost`. Its handler had finished the work (it sent the customer an email). What should the worker do, and what does that imply for the handler?
  options: ["Send fail with retry false, so that the job is not run a second time", "Claim the job again, then complete it under the new lease", "Report nothing more; the job may run again elsewhere, so the handler must be idempotent", "Retry the complete with backoff until the server accepts it, so the work is not lost"]
  answer: 2
  explanation: >-
    lease_lost means this worker no longer holds a live lease: it expired, and another worker may already have claimed the job. Nothing it sends will be accepted, and the job may well run again. That is at-least-once delivery, so a handler with an effect like an email must record what it did under a natural key and skip it the second time. Claiming again does not get the same job back on demand, and fail is refused for the same reason complete was.
- q: >-
    A team runs a jobs table in Postgres with `FOR UPDATE SKIP LOCKED`. Which change in their situation is the best reason to move to a broker or a log?
  options: ["Two workers sometimes ask for jobs at the same moment", "They need at-least-once delivery with retries after a backoff", "Several teams' services now need to consume the same events independently", "The jobs must be enqueued in the same transaction as the rows they act on"]
  answer: 2
  explanation: >-
    Fan-out to many independent consumers is what a log such as Kafka is built for, and a queue table gives each job to one worker. Enqueueing transactionally with your own data is the main reason to keep the queue in Postgres; retries with backoff and concurrent claims are exactly what SKIP LOCKED and leases provide.
- q: >-
    You finish milestone 2 and diff your handlers against the reference. Yours validate the queue name in a middleware; the reference validates it in each handler that takes one. The suite passes for both. What do you do?
  options: ["Change yours to match the reference, since the reference is the answer key", "Write down the difference, weigh both, and keep yours if you can defend it", "Delete the reference copy so that it does not bias the next milestone", "Ignore it: when the suite passes, a difference cannot matter"]
  answer: 1
  explanation: >-
    The reference is one good answer. A difference the suite does not see is exactly where judgement is needed: a middleware keeps the check in one place but must know which routes have a queue, while per-handler checks are explicit and repetitive. Decide, write the reason in your milestone note, and change only when convinced. Passing the suite says the contract holds, not that the design is good.
```
