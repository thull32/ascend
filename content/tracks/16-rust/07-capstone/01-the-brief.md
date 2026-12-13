---
slug: the-brief
title: "The brief: jobq, a durable job queue in Rust, built in five milestones"
description: What the capstone service is and why it was chosen, a tour of its contract, the repository set up on your machine with the starter, the spec and the conformance suite, the suite run against the reference and against the untouched starter, and how to use the reference without letting it think for you.
minutes: 20
difficulty: hard
tags: [rust, capstone, axum, postgres, job-queue, languages]
---
Every exercise in this track ran in a sandbox: one processor, no sockets, no files, a test file you could read. That was enough to judge an error type or a borrow. It cannot judge a transaction two workers race for, a process that has to drain before it exits, or a query that needs a timeout. The capstone moves to your machine, where those exist, and asks you to build one service to a written contract.

The service is `jobq`: a durable job queue with an HTTP API, backed by Postgres, and a worker that claims jobs under a lease and runs them a bounded number at a time. It was chosen because it is small enough to finish (the Rust reference is about 4,800 lines under `src/`, unit tests included, and 1,200 lines of integration tests) and because it contains every hard thing a production service contains: a state machine that must refuse invalid transitions, an HTTP contract with precise errors, concurrent claims that must never hand one job to two workers, leases and retries with backoff, an idempotency key that holds under concurrency, graceful shutdown of two programs, and logs and metrics someone on call could use.

A job queue on Postgres is not a toy design. The database already gives you durable writes, transactions and row locks, and `SELECT … FOR UPDATE SKIP LOCKED` lets many workers take different rows without waiting on each other; the lesson on [MVCC and locking](/learn/databases/relational-fundamentals/mvcc-and-locking) measures it at thousands of jobs a second per table, fifteen times the naive version. Its strongest argument is transactional enqueue: the job is inserted in the same transaction as the order it belongs to, so there is no "the row committed but the message was lost". Libraries such as Oban (Elixir) and River (Go) are built on that design and advertise exactly that property. It stops being the right tool when the queue is really a stream: many independent consumers reading the same events, replay, retention for days, or rates where a table that is all inserts, updates and deletes outruns vacuum. That is where a log such as Kafka or a managed queue earns its operational cost; [Queues and async processing](/learn/system-design/building-blocks/queues-and-async-processing) draws the line in more detail.

## The contract, in one sitting

The contract is [`capstones/SPEC.md`](https://github.com/thull32/ascend/blob/main/capstones/SPEC.md). Read it whole before you write code: it is about 460 lines, and every sentence with a **must** in it is checked by a test. What follows is the map, not a substitute.

A **job** is a JSON object payload on a named **queue**, with a state:

```mermaid
stateDiagram-v2
    [*] --> queued: enqueue
    queued --> running: claim
    queued --> cancelled: cancel
    running --> succeeded: complete
    running --> queued: fail with attempts left, after a backoff
    running --> running: claimed again after the lease expired
    running --> dead: fail for good, or lease expired on the last attempt
    succeeded --> [*]
    dead --> [*]
    cancelled --> [*]
```

**Leases and heartbeats.** A claim hands a job to a worker until `lease_expires_at`. The worker extends the lease with heartbeats and ends it with `complete` or `fail`. A lease is live while `now < lease_expires_at`; after that the old worker's requests are refused with `409 lease_lost`, even if no one else has taken the job yet. Expired leases are dealt with lazily, by the next claim on the queue: a job with attempts left goes to the new worker with `last_error` set to `"lease expired"`, one without becomes `dead`. Delivery is therefore at least once, and the spec says so in its non-goals: a handler must be idempotent.

**Retries.** A failed attempt with attempts left goes back to `queued` with `run_at = now + backoff(attempt)`, where `backoff(n) = min(2^(n-1), 300) × base` and `base` comes from `JOBQ_BACKOFF_SCALE_MS` (1 s by default, 20 ms in every test run). There is no jitter, so the tests can check times to the microsecond.

**Idempotency keys.** An `Idempotency-Key` header on an enqueue makes it safe to repeat. The same key on the same queue with a byte-for-byte identical body returns the original job (200, as it is now); with any other body, even one that differs only in whitespace, it is `409 idempotency_conflict`. Of many simultaneous requests with one key, exactly one creates the job.

**Every job is one JSON object with exactly 14 members**, nulls included, and times in RFC 3339 UTC at microsecond precision (what Postgres stores). The endpoints:

| Method and path | Does | Success |
|---|---|---|
| `POST /v1/queues/{queue}/jobs` | Enqueue (optional `Idempotency-Key`) | 201 with `Location`, or 200 for a replay |
| `GET /v1/jobs/{id}` | Read a job | 200 |
| `DELETE /v1/jobs/{id}` | Cancel a queued job | 200 |
| `POST /v1/queues/{queue}/claim` | Take up to `limit` ready jobs for `worker` | 200 `{"jobs": [...]}` |
| `POST /v1/jobs/{id}/heartbeat` | Extend a live lease | 200 |
| `POST /v1/jobs/{id}/complete` | Succeed, with an optional `result` | 200 |
| `POST /v1/jobs/{id}/fail` | Fail an attempt, `retry` defaulting to true | 200 |
| `GET /v1/queues/{queue}/stats` | Count the queue's jobs by state | 200 |
| `GET /healthz`, `GET /readyz`, `GET /metrics` | Liveness, readiness, Prometheus text | 200 |

Every error has one shape, `{"error": {"code": "not_found", "message": "job … not found"}}`, where `code` is the contract and `message` is for a person. The codes map to statuses (400 `invalid_request`, 404 `not_found`, 405 `method_not_allowed`, 409 for three conflicts, 413, 415, 500 `internal`, 503 `unavailable`), and when a request has several problems the first in the order 415, 413, 400, 404, 409 wins. A 500's message is fixed text; the cause goes to the log.

## Getting set up

You need Rust 1.98.1 or later (the starter's `Cargo.toml` sets `rust-version = "1.98.1"` and `edition = "2024"`), Docker for Postgres, and Python 3.11 or later for the suite, which uses only the standard library. The transcripts in this module were taken with rustc 1.98.1, Python 3.14.7 and Postgres 17.11, on a 32-thread Ryzen 9 9950X3D under WSL2, a shared machine.

Fetch only the `capstones/` directory of the repository, then make a repository of your own holding the starter, the spec, the suite and the compose file:

```bash
git clone --depth 1 --filter=blob:none --sparse https://github.com/thull32/ascend.git
cd ascend && git sparse-checkout set capstones && cd ..

mkdir jobq && cd jobq && git init -q
cp -r ../ascend/capstones/{SPEC.md,docker-compose.yml,conformance} .
mkdir rust && cp -r ../ascend/capstones/rust/starter rust/jobq
printf '__pycache__/\n' > .gitignore
git add -A && git commit -qm "jobq: the Rust starter, the spec and the conformance suite"
```

```text
 rust/jobq/src/worker/client.rs            |  113 ++
 rust/jobq/src/worker/kinds.rs             |   18 +
 42 files changed, 7373 insertions(+)
```

The project sits two directories below the spec on purpose. Its `Makefile` finds the suite at `../../conformance` and the compose file at `../../docker-compose.yml`, the same layout as upstream, so every target works unchanged. Keep the clone of `ascend` beside your repository: the reference lives in it, at `ascend/capstones/rust/reference`, where you can run it without reading it.

`make help` in `rust/jobq` lists the targets every project shares (`build test lint fmt check run worker db conformance image clean`). `make db` starts Postgres 17 from the compose file on `127.0.0.1:5440` (user, password and database `jobq`) and waits for its health check. Start it now: the reference needs it from its first run (your own code only from milestone 3), and the `Makefile`'s default `DATABASE_URL` already points at it. The machine these transcripts come from runs a Postgres 17 of its own on another port, so they were taken with `DATABASE_URL` and `JOBQ_ADDR` set on the command line; long paths in the output are cut with `…`.

## First contact

Start with what green looks like. In one terminal, run the reference; in another, all four milestones of the suite against it:

```bash
cd ../ascend/capstones/rust/reference
make run                                   # terminal 1: builds, then serves on 127.0.0.1:8080
for m in m2 m3 m4 m5; do make conformance M=$m; done    # terminal 2
```

```text
{"timestamp":"2026-12-13T13:49:42.701380Z","level":"INFO","message":"listening","addr":"127.0.0.1:18600","target":"jobq"}
```

```text
	python3 -m unittest discover -v -p 'm2_*.py'
test_last_error_survives_success (m2_http.BackoffTest.test_last_error_survives_success) ... ok
test_retry_backs_off_exponentially (m2_http.BackoffTest.test_retry_backs_off_exponentially) ... ok
…
Ran 52 tests in 3.018s

OK
…
Ran 8 tests in 10.441s
…
Ran 16 tests in 10.756s
…
Ran 9 tests in 4.540s

OK
```

That is 85 tests in under half a minute. Milestone 2's tests only speak HTTP to the server you started. From milestone 3 on, the suite also starts servers and workers of its own from the built binaries (`JOBQ_SERVER_CMD`, `JOBQ_WORKER_CMD`, which the `Makefile` sets), puts a TCP proxy between them and Postgres so it can make the database hang or vanish, and sends SIGTERM, SIGINT and SIGSTOP. The suite's README asks for built binaries there, not `cargo run`, because it judges how the process it started handles a signal and exits.

Now your own project, untouched. The starter compiles and its lint passes; its milestone-1 tests do not, and its server does not start:

```bash
cd ../../../../jobq/rust/jobq
make lint
cargo test --lib
make run
```

```text
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
…
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 23.94s
…
test result: FAILED. 0 passed; 22 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
…
thread 'main' (352176) panicked at src/main.rs:18:5:
not yet implemented: milestones 2 to 5: configuration, logs, store, listener, serve, shut down
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
make: *** [Makefile:35: run] Error 101
```

And the suite, with nothing listening:

```bash
make conformance M=m2
```

```text
setUpClass (m2_http.BackoffTest) ... skipped 'no jobq server at JOBQ_URL=http://127.0.0.1:18600 (timed out); start one first (see README.md)'
…
setUpClass (m2_http.ValidationTest) ... skipped 'no jobq server at JOBQ_URL=http://127.0.0.1:18600 (timed out); start one first (see README.md)'

----------------------------------------------------------------------
Ran 0 tests in 36.169s

OK (skipped=12)
```

Read the last line twice. `OK` with `Ran 0 tests` means nothing was checked, and `make` exits 0. If your server crashed at start-up, this is what a hurried glance mistakes for a pass. (On this machine a closed port times out after 3 s instead of refusing, which is why the run took 36 s; on yours it will probably say the connection was refused.)

### The starter's lint allowance

The starter's `Cargo.toml` has strict lints: clippy's `pedantic` group, `unwrap_used`, `expect_used`, `panic` and `todo` as warnings, `missing_docs` and `unreachable_pub` from rustc, and `make lint` turns every warning into an error. A skeleton cannot meet that bar, because every body is a `todo!()` and every parameter is unused. So `src/lib.rs` opens with a crate-level allowance:

```rust repo:capstones/rust/starter/src/lib.rs
#![allow(
    clippy::todo,
    unused_variables,
    dead_code,
    clippy::unused_async,
    clippy::needless_pass_by_value
)]
```

Deleted on the untouched starter, `make lint` fails with 178 errors: 60 for `todo`, most of the rest for unused variables, nine for arguments passed by value and not consumed, and a dozen items never used. The allowance exists so that the skeleton builds and you can run the tests from the first minute. It goes when the last `todo!()` does, at the end of milestone 5, and "lint clean without it" is part of that milestone's definition of done. You need not wait that long for the modules you have finished: once milestone 1 passes, move the allowance from `lib.rs` into the modules that still have `todo!()`s, as an inner `#![allow(...)]` at the top of each file, so finished code is held to the full bar while the rest is not.

## The five milestones

| | Adds | Checked by | Track modules it draws on | Build time (estimate) |
|---|---|---|---|---|
| 1 | The job's state machine, validated values, backoff, the error type: types and pure functions, no I/O | `cargo test --lib`: 22 tests in the starter, failing until you write the code | Errors and types; Traits and API design; Ownership | 4–6 h |
| 2 | Every endpoint on an in-memory store behind a `Store` trait: routing, extractors, error mapping, request ids, body limits | `make conformance M=m2` (52 tests) | Services in Rust; Errors and types; Concurrency and async | 8–12 h |
| 3 | The Postgres store: migrations, transactions, `SKIP LOCKED` claims, idempotency under concurrency, a timeout on every query | `make conformance M=m3` (8 tests) | Services in Rust; Concurrency and async | 10–14 h |
| 4 | The worker (bounded concurrency, heartbeats, cancellation) and graceful shutdown of both programs | `make conformance M=m4` (16 tests) | Concurrency and async; Services in Rust | 10–14 h |
| 5 | JSON logs, metrics, configuration validation, readiness, the image, a load test and a profile | `make conformance M=m5` (9 tests), plus your write-up | Services in Rust; Tooling and production | 8–12 h |

The hours are an estimate for someone who has done this track's exercises, building carefully and writing tests as they go; your first Postgres store may take longer, your fifth handler much less. Forty to sixty hours in all is a fair expectation. The order matters: each milestone uses the last one's types unchanged, which is why milestone 1 has no I/O at all. The lessons are [the domain and its errors](/learn/rust/capstone/domain-and-errors), [the HTTP API](/learn/rust/capstone/the-http-api), [the Postgres store](/learn/rust/capstone/the-postgres-store), [the worker and shutdown](/learn/rust/capstone/the-worker-and-shutdown) and [production readiness](/learn/rust/capstone/production-readiness). The starter's `README.md` lists, per milestone, the files to write and the lessons of this track that apply.

## How to use the reference

The reference passes every milestone and is written to the standard this track teaches. That makes it dangerous to read early: its decisions look obvious once you have seen them, and you lose the part of the exercise that teaches, which is making them. So the rule for each milestone is fixed:

1. Read the milestone's lesson up to "Build it first. Then come back." Build until the check passes.
2. Then read the matching part of the reference, and write down every difference between it and your code, however small: a type, a name, an order of checks, a lock.
3. For each difference, decide which side you would defend in review, and why. Change your code only where you lose the argument.

Differences are not automatically mistakes. The reference is one good answer; each milestone lesson names at least one of its choices that a competent engineer could make differently, and what that would cost. If you find one the lesson does not name, that is the exercise working. Running the reference as a black box is always allowed: when the spec seems ambiguous, ask the reference what it does, then decide whether you agree. Its `README.md` has a section of design notes, one paragraph per decision a reviewer would ask about (why one crate, why the store is generic, why queries are checked at run time, why its own accept loop); read the paragraphs for a milestone after you finish it, as the case for the other side of your argument.

## What done means

A milestone is done when three things are true.

- **The suite is green ten times in a row**, not once. The tests of milestones 3 and 4 race claims against each other, signal processes and time leases; a bug that shows one run in five is a bug. A loop that stops at the first failure, and counts a run that checked nothing as one:

```bash
for i in $(seq 10); do
  for m in m2 m3 m4 m5; do
    out=$(make conformance M=$m 2>&1) && ! grep -q "Ran 0 tests" <<<"$out" || { echo "run $i: $m failed"; break 2; }
  done
  echo "run $i: green"
done
```

Against the reference that printed `run 1: green` through `run 10: green` in about five minutes; with the server stopped, it printed `run 1: m2 failed`. The `grep` is there because of the trap above: with no server, `make conformance` exits 0, so without it the loop counts a run that tested nothing as green. When a run fails, rerun that milestone without the redirect and read the message: every failure says what the spec expects, with the request and the response.

- **The linters are clean at the starter's strict setting**: `make lint`, which is `cargo fmt --check` and clippy with `-D warnings` over every target, and by milestone 5 without the allowance.
- **You wrote a short note** for the milestone: what you would change next time, and the differences from the reference you decided to keep, each with its reason. Three to ten lines. The notes are what you will reread before an interview, and the habit of writing them is what a design review asks of a senior engineer anyway.

## The same contract in Go

The Go track ends in the same service, to the same `SPEC.md`, judged by the same suite; only the starter and reference differ (`net/http`, pgx and `log/slog` in place of axum, sqlx and `tracing`). The suite cannot tell the two references apart, which is what makes the comparison honest: wherever the code differs, the difference is idiom, not requirements. The sharpest example arrives in milestone 1. Rust puts the lease inside the `running` state, so a queued job with a worker cannot be built; Go has no sum types, so its `Job` keeps `Worker` and `LeaseExpiresAt` as fields whose zero values mean "not running", and the methods and the database's `CHECK` constraints keep them consistent. If you know both languages, read [the Go track's brief](/learn/go/capstone/the-brief) and keep its milestone lessons open beside these: each milestone lesson here ends with one concrete contrast.

## Senior signals

- You can say why a job queue on Postgres is a sound default (transactional enqueue, `SKIP LOCKED`, one system to run) and name the workload that should move off it.
- You read a contract for its **must**s before writing code, and treat an ambiguity as a question to settle and write down, not a guess.
- You know that `Ran 0 tests … OK` is not a pass, and that a concurrency suite green once is not green.
- You keep lint allowances scoped to the code that needs them and remove them as soon as it no longer does.
- You compare your design with a reference difference by difference and can defend each choice you kept.
- You can explain where Rust's types carry an invariant that Go keeps with methods and constraints, and what each costs.

## Check yourself

```quiz
- q: |-
    You run `make conformance M=m2` after a change and the last lines are:

    ```text
    Ran 0 tests in 36.169s

    OK (skipped=12)
    ```

    What do you conclude?
  options: ["Nothing was checked: no server answered at JOBQ_URL", "Milestone 2 passes: every test class was skipped as not applicable", "The suite found no tests because M must be m2_http", "Milestone 2 passes, but slowly, because the server is in debug mode"]
  answer: 0
  explanation: >-
    Each test class skips itself in setUpClass when GET /healthz at JOBQ_URL does not answer, so a crashed or unstarted server produces zero tests and an OK status, and make exits 0. The 36 seconds are twelve 3-second connection timeouts. A slow server would still run the 52 tests, and the pattern m2 is the Makefile's own (it matches m2_*.py).
- q: >-
    A worker's lease on a job expired 50 ms ago, and no other worker has claimed the job since. The worker's heartbeat arrives now. What does the server answer, and what does GET /v1/jobs/{id} show afterwards?
  options: ["404 not_found, because an expired job leaves the queue", "200 with a lease from now, since nobody else wanted the job", "409 lease_lost, and GET still shows it running on the old lease", "409 lease_lost, and GET shows it queued with last_error set"]
  answer: 2
  explanation: >-
    A lease is live only while now is before lease_expires_at, so the heartbeat is refused whether or not anyone else has the job. Expiry is lazy: nothing changes the stored job until the next claim on its queue takes it back (or buries it), so GET returns it as stored, running with a lease_expires_at in the past. Renewing a lapsed lease would let two workers believe they hold the job once a claim does arrive.
- q: >-
    You have finished milestone 1 and want job.rs, rules.rs and error.rs held to the full lint bar while the other modules still contain todo!() bodies. Which change does a reviewer accept?
  options: ["Change make lint to pass -A warnings until milestone 5 is done", "Add #[allow(clippy::todo)] to every function that still has a todo!()", "Delete the allowance in lib.rs and fix the 178 errors that appear", "Move the allowance into each unfinished module as an inner #![allow]"]
  answer: 3
  explanation: >-
    An inner #![allow(...)] at the top of each unfinished module keeps the skeleton building while the finished modules get every lint. Deleting the allowance breaks the build on code you have not written yet; per-function attributes miss the unused-variable and dead-code lints and are noise to remove later; -A warnings switches the bar off for the finished code too, which is the opposite of the goal.
- q: >-
    Your milestone 3 passes the suite nine times out of ten; the tenth run fails test_concurrent_claims_never_share_and_never_wait with one job returned to two claimers. What is the right reading?
  options: ["Postgres was slow that run; raise JOBQ_DB_TIMEOUT_MS", "The test is flaky on a shared machine; record the pass and move on", "The suite needs more ports; widen JOBQ_TEST_PORTS", "A real race: two claims can lock and return the same row"]
  answer: 3
  explanation: >-
    A job handed to two workers is exactly what the spec forbids, and a race shows only on the runs where two transactions interleave in the wrong window. Done means green ten times in a row because concurrency bugs are probabilistic. A timeout would give 503s, not a shared job, and the port range only limits the servers the suite starts itself.
- q: >-
    A team runs payments on Postgres and wants to add background jobs: sending receipts after each payment commits, about 200 a second at peak. Another team proposes Kafka for it. Which argument decides it for a Postgres queue?
  options: ["A Postgres queue needs no idempotent handlers", "Postgres is always faster than Kafka at this rate", "The job can be enqueued in the payment's own transaction", "Kafka cannot deliver a message more than once"]
  answer: 2
  explanation: >-
    Enqueueing in the same transaction as the payment removes the dual write: either both commit or neither does, with no outbox to build. 200 jobs a second is well inside what one SKIP LOCKED table sustains. Speed is not the deciding difference at this rate, Kafka is also at least once in the usual configuration, and a Postgres queue with leases is at least once too, so handlers must be idempotent either way.
- q: >-
    After milestone 2 you compare with the reference: yours stores jobs in a tokio::sync::Mutex, the reference in a std::sync::Mutex that no method holds across an .await. What do you do with the difference?
  options: ["Write it down and decide by the lock's use, then defend the choice", "Ask on a forum which mutex the community prefers", "Switch to the reference's choice: the reference is the answer key", "Keep yours: the suite passed, so both are equally correct"]
  answer: 0
  explanation: >-
    The reference is one good answer, not the answer, and a green suite only says both meet the contract. The decision has a reason you can state: a lock never held across an await is cheaper and simpler as a std mutex, which is the rule of the lesson on shared state in async code; if your critical section does await, the Tokio mutex is right. Writing the difference and its reason down is the point of the comparison.
```
