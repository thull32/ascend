---
slug: the-worker-and-shutdown
title: "Milestone 4: the worker, and stopping two programs without losing work"
description: Build jobq's worker with bounded concurrency, heartbeats and cancellation by CancellationToken and select!, shut both programs down in the right order within their timeouts, and test the worker against a fake server on Tokio's paused clock, with the five ways it goes wrong reproduced against the conformance suite.
minutes: 25
difficulty: hard
tags: [rust, capstone, tokio, cancellation, select, semaphore, graceful-shutdown, signals, languages]
---
Milestone 3 gave `jobq` a server that keeps its promises under concurrency. Milestone 4 adds the other program, `jobq-worker`, and makes both of them stop properly. The worker claims jobs from one queue over HTTP, runs a bounded number at once, keeps each job's lease alive with heartbeats, and reports how each ended. Then a deploy sends SIGTERM to both, and everything that was half-done has to end up either finished or safely abandoned to its lease.

This is the milestone where the [concurrency and async](/learn/rust/concurrency-and-async/tasks-cancellation-and-structured-concurrency) module stops being exercises. Every bug in it is a question of which future gets dropped at which `.await`, and nearly all of them pass a manual test: start the worker, enqueue a job, watch it succeed. The files are `src/worker.rs` with `worker/client.rs` and `worker/kinds.rs`, `src/bin/jobq-worker.rs`, `src/serve.rs` and `src/shutdown.rs`. It is checked by `conformance/m4_worker.py`:

```bash
make run                  # the server, in one terminal
make conformance M=m4     # in another
```

Against the reference (shared 32-thread Ryzen 9 9950X3D under WSL2, Rust 1.98.1, Postgres 17.11; another port and database than the Makefile's, which the output does not depend on):

```text
test_runs_up_to_concurrency_jobs_at_once (m4_worker.ConcurrencyTest.test_runs_up_to_concurrency_jobs_at_once) ... ok
test_gives_up_a_job_whose_lease_it_lost (m4_worker.HeartbeatTest.test_gives_up_a_job_whose_lease_it_lost) ... ok
test_heartbeats_keep_a_long_job_leased (m4_worker.HeartbeatTest.test_heartbeats_keep_a_long_job_leased) ... ok
…
test_finishes_in_flight_requests_and_refuses_new_connections (m4_worker.ServerShutdownTest.test_finishes_in_flight_requests_and_refuses_new_connections) ... ok
test_drains_running_jobs_and_claims_no_more (m4_worker.WorkerShutdownTest.test_drains_running_jobs_and_claims_no_more) ... ok
test_shutdown_timeout_cancels_jobs_and_leaves_them_leased (m4_worker.WorkerShutdownTest.test_shutdown_timeout_cancels_jobs_and_leaves_them_leased) ... ok
test_unreachable_server_is_not_fatal (m4_worker.WorkerShutdownTest.test_unreachable_server_is_not_fatal) ... ok

----------------------------------------------------------------------
Ran 16 tests in 11.005s

OK
```

The suite starts the binaries itself, times their start-up, signals them and reads their exit status, so point `JOBQ_WORKER_CMD` and `JOBQ_SERVER_CMD` at built binaries (`make conformance` does). `cargo run` does hand SIGTERM to your program on Linux and macOS, since it replaces itself with it, but it compiles first whenever anything changed, and a failed build exits with cargo's status, not yours. Expect the build to take 8 to 12 hours, an estimate; the worker's loop is short, and most of the time goes into deciding what each `select!` may drop.

## The decisions this milestone forces

### How many jobs does the worker hold, and what counts against the limit?

The SPEC counts "running jobs plus jobs being claimed" against `JOBQ_CONCURRENCY`, and the claim asks for exactly the free slots. Counting only running jobs lets a claim in flight overshoot. A `tokio::sync::Semaphore` with one permit per slot is the natural counter: wait for one permit, take every other free one without waiting, claim that many, give back the permits the claim did not fill, and move one permit into each job's task, where dropping it frees the slot whatever way the task ends. [Backpressure and blocking](/learn/rust/concurrency-and-async/backpressure-and-blocking), "Limiting concurrency with a semaphore", is this shape with a `JoinSet`. A worker pool of `N` long-lived tasks is the alternative; it bounds running jobs but makes "claim as many as are free" a coordination problem between the tasks.

### What does a lost lease mean for the work that is running?

A 409 `lease_lost` on a heartbeat means another worker may already be running the job. Finishing anyway wastes the work (the report will be refused) and, worse, runs the job twice at the same moment, which is a different bug from running it twice in sequence. The SPEC says: cancel the handler and report nothing. Other heartbeat failures (a timeout, a 503) are not news about the lease, so they are logged and retried at the next tick; two thirds of the lease remain. [Failure detection and leases](/learn/system-design/distributed-systems/failure-detection-and-leases) explains why the lease, not the worker's own belief, decides who holds the job.

### Which futures may lose a `select!`, and which must not?

Each job runs a race between its handler, a heartbeat loop and the shutdown's last resort; the claim loop races a free slot against the shutdown. Losing a race is being dropped, and a future can only be parked at an `.await` ([the async mental model](/learn/rust/concurrency-and-async/the-async-mental-model)), so go through every branch and ask what a drop at each of its `.await`s leaves behind ([tasks, cancellation and structured concurrency](/learn/rust/concurrency-and-async/tasks-cancellation-and-structured-concurrency), "Cancel safety"). Waiting for a permit or for a timer: nothing. A heartbeat request in flight: at worst a lease not extended. A handler: whatever the handler wrote halfway, which is why the SPEC asks handlers to be idempotent and to tolerate cancellation. A claim request in flight: jobs the server has already committed to this worker, which nobody will run. The claim is the one future here that must not be in a race.

### In what order does each program stop, and what bounds each step?

The server: stop accepting (close the listener, so new connections are refused), report not ready on `/readyz`, let requests in flight finish for up to `JOBQ_SHUTDOWN_TIMEOUT_MS`, drop what is left, close the pool, exit 0. The worker: stop claiming, let running jobs finish, heartbeat and report for up to its shutdown timeout, then cancel the rest without reporting (their leases expire and another worker runs them), exit 0. Every wait has a deadline, because the platform's SIGKILL comes at a fixed time whether you are done or not ([configuration and start-up](/learn/rust/services-in-rust/configuration-and-startup), "Graceful shutdown inside the kill window").

### How do signals get in?

Install the SIGTERM and SIGINT handlers at start-up, before anything slow, and turn the first signal into a cancelled `CancellationToken` that the rest of the program watches. Installing them lazily (when a future is first polled) means a signal during migrations is lost; in a container where your binary is PID 1, a signal with no handler installed is ignored outright, as the configuration lesson measured in "`SIGTERM` and PID 1".

### How do you test timing without waiting for it?

A heartbeat every 10 seconds, a 30-second lease and a 10-second drain make real-time tests slow and flaky. Take the server as a trait (`worker::Api`), give the tests a fake that records each call with the time it arrived, and run them with `#[tokio::test(start_paused = true)]`, where time advances only when every task is waiting on a timer ([testing Rust services](/learn/rust/services-in-rust/testing-rust-services), "Async tests and time"). Timings then come out exact, and ten simulated seconds take milliseconds.

## Working through it

1. **Signals.** `shutdown::signalled()` installs both handlers and returns a future. Check: the idle-server test, once `main` uses it.
2. **The server's shutdown**, first with `axum::serve(...).with_graceful_shutdown(...)` and a deadline around it. Check: `m4_worker.ServerShutdownTest`. Then, for the SPEC's connection timeouts, the starter's comment in `serve.rs` describes the accept loop the reference ended up with.
3. **The client and the kinds.** `HttpApi` with a request timeout on every call; the kinds as plain `async fn`s. Check: `m4_worker.KindsTest` with a worker of concurrency 1 and no heartbeats yet.
4. **The claim loop with slots.** Check: `m4_worker.ConcurrencyTest`, and a paused-clock test that replays the fake's calls and counts held jobs.
5. **Heartbeats and lost leases.** Check: `m4_worker.HeartbeatTest`, and paused-clock tests for the heartbeat times and for a refused heartbeat.
6. **The drain.** Check: `m4_worker.WorkerShutdownTest`.

### Reading a failing check

From the first trap below:

```text
FAIL: test_runs_up_to_concurrency_jobs_at_once (m4_worker.ConcurrencyTest.test_runs_up_to_concurrency_jobs_at_once)
AssertionError: 9 not less than or equal to 3 : with JOBQ_CONCURRENCY=3 the worker never runs more than 3 jobs at once
```

"9" is not a count from the server. The test enqueues nine `sleep` jobs of 400 ms, and each `sleep` job reports `started_at` and `finished_at` from the worker's clock; the test sorts those intervals and finds the deepest overlap. All nine ran at once. The sentence after the colon is the SPEC's "Bounded concurrency" bullet, and its next clause, "It claims with `limit` = the number of free slots", is the line the trap broke. A second assertion in the same test watches `stats` from the server's side, which catches a worker that claims too much but runs it slowly.

## The traps

Each was reproduced by one change to a scratch copy of the reference, and run against the reference server.

### A worker that exceeds its concurrency

The claim asks for `concurrency` jobs on every pass, with no slot accounting: the obvious port of "fetch a batch, process it". The first claim gets three jobs and spawns them; the loop goes straight round, the next claim gets three more. The suite's failure is the one read above. The reference's own unit test, on the paused clock against the fake, catches it without a server:

```text
---- worker::tests::holds_at_most_concurrency_jobs_and_claims_only_free_slots stdout ----
thread 'worker::tests::holds_at_most_concurrency_jobs_and_claims_only_free_slots' (650223) panicked at src/worker/tests.rs:213:17:
asked for 2 jobs while holding 2
```

### A worker that does not drain on SIGTERM

`run` returns as soon as the claim loop stops, so `main` returns and the Tokio runtime drops every running job. The process exits 0 promptly, which is why it looks fine. Its jobs do not:

```text
FAIL: test_drains_running_jobs_and_claims_no_more (m4_worker.WorkerShutdownTest.test_drains_running_jobs_and_claims_no_more)
AssertionError: 'running' != 'succeeded'
- running
+ succeeded
 : job member state; job: {'id': '01a26fb5-a30e-7440-88e7-f0db3894a835', 'queue': 't-bytvpfa1hwp6', 'state': 'running', 'payload': {'kind': 'sleep', 'ms': 1500}, 'result': None, 'last_error': None, 'attempt': 1, 'max_attempts': 5, 'priority': 0, 'run_at': '2026-12-13T14:01:44.462826Z', 'lease_expires_at': '2026-12-13T14:02:14.472655Z', 'worker': 'worker-ww4y6tujl679', 'created_at': '2026-12-13T14:01:44.462826Z', 'updated_at': '2026-12-13T14:01:44.472655Z'}
```

Each job that was a second from done now waits thirty seconds for its lease to expire, then runs again from the start with one attempt fewer. Every deploy does this to every job in flight.

### A server that drops requests in flight

`serve` returns as soon as the accept loop stops, and the `JoinSet` that owns the connections is dropped with it, which aborts every connection task: the hand-written form of selecting between `axum::serve` and the signal and returning from `main`.

```text
FAIL: test_finishes_in_flight_requests_and_refuses_new_connections (m4_worker.ServerShutdownTest.test_finishes_in_flight_requests_and_refuses_new_connections)
AssertionError: False is not true : the server waits for the request in flight
```

The test holds a `GET` on the database through its proxy, sends SIGTERM, and checks that new connections are refused while the process stays alive. Here the process had already gone. A client whose `complete` was cut off this way does not know whether it landed, and retries into a 409.

### A claim dropped mid-flight

The claim raced against the shutdown in a `select!`, so that a SIGTERM does not wait for it. To make a claim reliably in flight at the signal, the scratch server sleeps one second after committing each claim, a slow network in miniature. A script enqueues an `echo` job, waits until the server has granted it, and sends SIGTERM to the worker. The trap worker, then the reference's:

```text
50.550 the server granted it:  state=running worker=w-demo attempt=1 lease_expires_at=2026-12-13T14:02:20.523387Z
50.568 SIGTERM to the worker
50.573 worker exited 0
52.076 the job now:            state=running worker=w-demo attempt=1 lease_expires_at=2026-12-13T14:02:20.523387Z result=None
```

```text
53.210 the server granted it:  state=running worker=w-demo attempt=1 lease_expires_at=2026-12-13T14:02:23.18622Z
53.228 SIGTERM to the worker
54.212 worker exited 0
55.715 the job now:            state=succeeded worker=None attempt=1 lease_expires_at=None result=hi
```

The trap worker saved one second and stranded a job for thirty: the server had committed it to `w-demo`, nobody was running it, and the next claim after its lease expires will hand it out again with `last_error` "lease expired" and one attempt spent. The reference waited for the response (its log says `draining: waiting for running jobs` with one running), ran the job, reported it and exited.

### A worker that outlives its lease

The heartbeat loop treats 409 `lease_lost` like any other failure: log it, try again at the next tick. The suite's lost-lease test freezes the worker with SIGSTOP during a 30-second job, lets `thief` claim it, resumes the worker and enqueues an `echo`, which can only run once the worker gives up the stolen job:

```text
FAIL: test_gives_up_a_job_whose_lease_it_lost (m4_worker.HeartbeatTest.test_gives_up_a_job_whose_lease_it_lost)
AssertionError: 28.818060347002756 not less than 5 : the worker freed its slot 28.8s after its lease was lost: on a heartbeat answered 409 lease_lost it must cancel the job (SPEC.md, The worker)
```

The slot came free only when the 30-second sleep ended. The same scenario by hand, with a 3-second job so that it ends, and the worker's log after it wakes:

```text
 1.35s thief claimed it: thief attempt 2
 4.41s w-demo's log since it woke:
   00.662 WARN heartbeat failed; retrying at the next tick the server answered 409 lease_lost: worker w-demo does not hold a live lease on job 01a26ffb-718a-75a8-b706-2c128b9658db
   …
   02.003 WARN heartbeat failed; retrying at the next tick the server answered 409 lease_lost: worker w-demo does not hold a live lease on job 01a26ffb-718a-75a8-b706-2c128b9658db
   02.320 INFO job succeeded
   02.324 WARN reporting the outcome failed: the job is left to its lease the server answered 409 lease_lost: worker w-demo does not hold a live lease on job 01a26ffb-718a-75a8-b706-2c128b9658db
```

For about 1.7 seconds two workers ran the same job at the same time. With an email it is two emails; with a handler that writes a file or charges a card it is a race between two writers. The suite sees the held slot; the duplicate itself shows only in logs like these. The reference's log for the same scenario has one line: `lease lost: the job was cancelled, and is not reported`.

## Build it first. Then come back.

Stop here until `make conformance M=m4` passes, your paused-clock tests pass, and you have answered, in a comment beside each `select!`, what a drop of every branch leaves behind.

## Reviewing against the reference

### Slots: one wait, then everything free

```rust repo:capstones/rust/reference/src/worker.rs
            let mut held = tokio::select! {
                permit = slots.clone().acquire_owned() => match permit {
                    Ok(permit) => permit,
                    Err(_) => break, // closed: never, since nothing closes it
                },
                () = shutdown.cancelled() => break,
            };
            while let Ok(more) = slots.clone().try_acquire_owned() {
                held.merge(more);
            }
            let asked = held.num_permits();
```

`OwnedSemaphorePermit::merge` and `split` turn one permit into a batch and back: the claim holds `asked` permits, each job takes one with `held.split(1)`, and `drop(held)` returns the unfilled rest. Losing the first `select!` costs only a place in the semaphore's queue, which nobody needs after a shutdown.

### The claim is not in a race

```rust repo:capstones/rust/reference/src/worker.rs
            // Not raced against `shutdown`: a claim the server has granted
            // must reach us, or its jobs would sit out their leases unrun.
            // The client's request timeout bounds it instead.
            let claimed = self.api.claim(asked, lease).await.unwrap_or_else(|e| {
                warn!(error = %crate::error::chain(&e), "claim failed");
                Vec::new()
            });
```

The price is visible in the trap above: a shutdown can wait for a slow claim, up to the client's 10-second request timeout. A claim that times out on the client may still have been granted, so a hung server can strand jobs either way; the reference minimises the window rather than closing it, which at-least-once delivery allows.

### Three futures race for each job

```rust repo:capstones/rust/reference/src/worker.rs
    let outcome = tokio::select! {
        result = kinds::run(&job) => Outcome::Finished(result),
        () = keep_leased(&*api, job.id, lease) => Outcome::LeaseLost,
        () = abandon.cancelled() => Outcome::Abandoned,
    };
```

`keep_leased` returns only on `lease_lost`, so its branch winning means exactly that. `abandon` is a second `CancellationToken`, cancelled only when the drain runs out of time, distinct from the token that stops claiming: two tokens for two stages. The report after the race is deliberately outside it, so a job that finished is reported even if the drain expires meanwhile. And `keep_leased` uses `interval_at` with `MissedTickBehavior::Delay`, so a slow heartbeat is followed by a full period rather than a burst of catch-up requests.

### The drain, bounded twice

```rust repo:capstones/rust/reference/src/worker.rs
        jobs.close();
        if tokio::time::timeout(shutdown_timeout, jobs.wait())
            .await
            .is_err()
        {
            warn!(
                running = jobs.len(),
                "drain timed out: cancelling the jobs still running, which are left to their leases"
            );
            abandon.cancel();
            jobs.wait().await;
        }
```

A `TaskTracker` rather than a `JoinSet`: nobody needs the jobs' outputs, finished tasks free their memory at once, and `jobs.len()` reports how many are still running for the log. The second `wait` is unbounded but safe, because every task's `select!` has the `abandon` branch and returns as soon as it is polled.

### The server: a hand-written accept loop

```rust repo:capstones/rust/reference/src/serve.rs
    drop(listener);
    info!(connections = connections.len(), timeout = ?drain_timeout, "draining");
    if tokio::time::timeout(drain_timeout, graceful.shutdown())
        .await
        .is_ok()
    {
        return Drain::Clean;
    }
    // Aborting a connection's task drops its handler wherever it is waiting,
    // which gives back its database connection: a handler must be cancel safe
    // (see `store::postgres`).
    connections.shutdown().await;
    Drain::TimedOut
```

This is the choice a competent engineer could make differently. `axum::serve(...).with_graceful_shutdown(...)` inside a `select!` with a deadline, plus a `tower-http` timeout layer for request bodies, covers the shutdown tests in under twenty lines; this application's own server does exactly that ([configuration and start-up](/learn/rust/services-in-rust/configuration-and-startup), "Two stages, two deadlines"). What it does not give you is a header read timeout, which also bounds idle keep-alive connections, or a write timeout for a client that stops reading. The reference pays about two hundred lines of `serve.rs`, including a hand-written `AsyncWrite` wrapper, for those two, because the SPEC asks for a timeout on every inbound operation. A service behind a proxy that already enforces them could skip both, and say so in a comment. The `Drain` value it returns is `#[must_use]`, and `main` logs a warning on `Drain::TimedOut` before closing the pool under a one-second bound of its own.

### Time on the fake's clock

```rust repo:capstones/rust/reference/src/worker/tests.rs
    assert_eq!(
        beats,
        (1..=10).map(secs).collect::<Vec<_>>(),
        "a 3 s lease is renewed every second"
    );
    assert_eq!(fake.reports()[0].0, ms(10_500));
```

Exact equality on times, which only the paused clock makes possible. The fake keeps its recorded calls in a `std::sync::Mutex` that no method holds across an `.await`, the cheap lock [shared state in async](/learn/rust/concurrency-and-async/shared-state-in-async) recommends. The reference's worker tests, fourteen of them including the kinds, ran in 0.05 s.

### The same milestone in Go

The [Go track's milestone 4](/learn/go/capstone/the-worker-and-shutdown) has the same loop, a weighted semaphore, and the same refusal to abandon a granted claim. Go cannot simply decline to race a call, because cancellation there travels in the `context` the call receives, so it strips it explicitly:

```go repo:capstones/go/reference/internal/worker/worker.go
		// A claim the server has granted must reach us even if ctx is
		// cancelled meanwhile, or its jobs would sit out their leases.
		jobs, err := w.client.claim(context.WithoutCancel(ctx), n, w.cfg.Lease)
```

In Rust, a call that is not raced cannot be cancelled; in Go, a call whose context is not cancelled will not be. The same decision, written in opposite directions. Go's server needs no accept loop of its own, either: `http.Server` has header, read, write and idle timeouts as fields.

## Self-review checklist

- Jobs held never exceed `JOBQ_CONCURRENCY`, counting claims in flight, and a claim asks for exactly the free slots (SPEC, "Bounded concurrency").
- After a short claim or a failed one, the worker waits `JOBQ_POLL_MS`; after a full one, it claims again as soon as a slot frees.
- Heartbeats run every third of the lease, and a slow one does not trigger a burst.
- A 409 `lease_lost` cancels the handler and reports nothing; other heartbeat errors are logged and retried.
- Every `select!` has a comment saying what a drop of each branch leaves behind, and the claim is in none of them.
- Each handler tolerates being dropped at any `.await` and is safe to run twice (SPEC, "Non-goals").
- Every task has an owner (`TaskTracker` or `JoinSet`), and every wait at shutdown has a deadline.
- Signal handlers are installed at start-up, before connecting to the database.
- The server refuses new connections at once on SIGTERM, answers 503 on `/readyz` while draining, and exits 0 after the drain or its timeout.
- The worker exits 0 after its drain, leaving abandoned jobs unreported.
- An unreachable server is logged and retried, never fatal.
- Paused-clock tests pin the heartbeat times, the concurrency bound, a lost lease and both drains.

## Senior signals

- You can name, for every `.await` in a worker, what is lost if the future is dropped there, and you keep the one non-idempotent step (a granted claim) out of every race.
- You count work being acquired, not just work running, against a concurrency limit.
- You treat a lost lease as an order to stop, because a duplicate running in parallel is worse than one that runs later.
- You design shutdown as ordered stages with their own deadlines inside the platform's kill window, and two tokens where there are two stages.
- You test timing on a paused clock with exact assertions, and you read your worker's logs for what a test sees only indirectly, such as a job running twice at once.

## Check yourself

```quiz
- q: >-
    A worker claims with `limit` equal to `JOBQ_CONCURRENCY` on every pass of its loop and spawns whatever comes back. With nine 400 ms jobs waiting and a concurrency of 3, what does `m4_worker.ConcurrencyTest` report?
  options: ["That the worker exited, since spawned tasks have no owner", "A timeout, because the server refuses claims above the limit", "Nothing: each claim asks for only three jobs at a time", "That nine jobs ran at once, against a limit of three"]
  answer: 3
  explanation: >-
    Each claim asks for three, but nothing stops the next claim while the first three run, so all nine run together; the test measures the overlap of the jobs' own start and finish times. The server enforces no per-worker limit, and the tasks keep running whether or not anyone holds their handles. The SPEC counts running jobs plus jobs being claimed and claims only the free slots.
- q: >-
    To make shutdown faster, a reviewer suggests racing the worker's claim request against the shutdown token in a select!. What does that cost?
  options: ["The jobs are run twice, since the server retries the response", "Jobs the server already granted sit unrun until their leases expire", "A panic, because a reqwest future cannot be dropped mid-request", "Nothing: a dropped HTTP request is never processed by the server"]
  answer: 1
  explanation: >-
    Dropping the future closes the connection, but the server may already have committed the claim. Those jobs are running under this worker's name with nobody running them; after the lease they are handed out again with an attempt spent. Measured, the trap stranded a job for its whole 30-second lease while the reference waited one second and ran it. Dropping a reqwest future is safe, and the server does not resend responses.
- q: >-
    A worker's heartbeat loop logs a 409 lease_lost and keeps the handler running, as it does for timeouts. What does the conformance suite report?
  options: ["`ConcurrencyTest` fails: two jobs count against one slot", "Nothing fails, because the stolen job still ends with the thief", "`WorkerShutdownTest` fails: the drain waits for the lost job", "`HeartbeatTest` fails: the slot is freed long after the lease is lost"]
  answer: 3
  explanation: >-
    The lost-lease test steals a 30-second job from a frozen worker with one slot, resumes it, and expects the next job to run within 5 seconds. A worker that keeps running the stolen job holds its only slot until the sleep ends: measured, 28.8 seconds. The stolen job does end with the thief, which the test also checks, but that is not what fails. Meanwhile two workers run the same job in parallel, which only the worker's own log shows directly. ConcurrencyTest and the shutdown tests never lose a lease.
- q: >-
    In the reference, each job's task races its handler, a heartbeat loop and an `abandon` token. Which branch's drop needs the most care from whoever writes it?
  options: ["The handler, which may have done half its work when dropped", "The `abandon` token's future, which is not cancel safe", "None: a select! drops only branches that have not started", "The heartbeat loop, because a dropped heartbeat loses the lease"]
  answer: 0
  explanation: >-
    Every branch has started and is parked at some .await when another wins. A dropped heartbeat in flight at worst fails to extend a lease the worker is about to give up anyway, and CancellationToken's cancelled() is cancel safe. A handler can be dropped between two side effects, which is why the SPEC asks handlers to tolerate cancellation and to be idempotent: the job will run again elsewhere.
- q: >-
    A server's `main` selects between `axum::serve(listener, app)` and the SIGTERM future, and returns when the signal wins. Which m4 test fails, and with what?
  options: ["None, because hyper finishes each request before closing its connection", "`ServerShutdownTest`, saying the server should wait for the request in flight", "`ServerShutdownTest`, saying new connections were still accepted after SIGTERM", "`WorkerShutdownTest`, because the worker cannot report its jobs"]
  answer: 1
  explanation: >-
    When the signal branch wins, the serve future is dropped, with every connection task it owns, and main returns; the in-flight request is cut off and the process is gone. The suite checks that the server refuses new connections and stays alive for the request it holds, and the second check fails. Only graceful shutdown makes hyper finish requests; a dropped serve future finishes nothing. The worker tests run against a different server.
- q: >-
    The reference's test asserts that heartbeats arrive at exactly 1, 2, … 10 seconds for a 3-second lease, and the test takes milliseconds. Why are the times exact?
  options: ["On the paused clock, time jumps to the next timer only when every task waits", "The fake server answers instantly, so no time passes during calls", "`interval` corrects drift, so ticks land on whole seconds in real time", "The test rounds each recorded time to the nearest second"]
  answer: 0
  explanation: >-
    With start_paused, Tokio's clock does not move with the wall clock: when every task is idle waiting on a timer, the runtime advances time straight to the earliest deadline. Nothing runs between ticks, so each heartbeat is recorded at its exact deadline, and ten seconds take no real time. The fake answering quickly helps, but on a real clock the times would still drift by scheduling jitter, and the test compares durations exactly, without rounding.
```
