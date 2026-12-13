---
slug: the-worker-and-shutdown
title: "Milestone 4: the worker and shutdown, where every goroutine needs an owner"
description: The jobq worker with bounded concurrency that counts claims as well as running jobs, heartbeats and what a lost lease means for work in flight, cancellation through context, and graceful shutdown of both binaries in order, with a worker that overclaims, one that does not drain, a server that drops requests and a worker that outlives its lease reproduced against the suite.
minutes: 25
difficulty: hard
tags: [go, golang, capstone, goroutines, context, semaphore, graceful-shutdown, signals, leases, heartbeats]
---
Milestone 3 gave you a queue that hands each job to exactly one caller. Milestone 4 writes that caller, `jobq-worker`, and teaches both programs to stop. Neither half has an interesting happy path. A worker that claims a job, runs it and reports it is a page of code. What makes it a milestone is the set of questions about time: what the worker holds while it waits, what happens to a job when the worker freezes past its lease, and what each process does in the seconds between SIGTERM and exit.

This is where the whole concurrency module of the track is applied at once. Every goroutine the worker starts needs the three answers from [goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes): an owner, a way to stop, and someone who waits. The starter makes the point by panicking at the first line:

```text
$ JOBQ_URL=http://127.0.0.1:18599 JOBQ_QUEUE=emails ./bin/jobq-worker
panic: TODO(milestone 4)

goroutine 1 [running]:
main.run(...)
```

It is checked by the conformance suite's milestone 4, which starts your worker and your server itself, sends them SIGTERM, SIGINT, SIGSTOP and SIGCONT, and reads their output:

```bash
make conformance M=m4
```

and by `make test` under the race detector, where your worker's tests run against the real API on a `memstore` behind `httptest.NewServer`. The reference passes the 16 m4 tests in 11.9 s here (Go 1.27.5 on a 32-thread Ryzen 9 9950X3D under WSL2, a shared machine). Expect **eight to twelve hours** for the build: an estimate, most of which goes into the drain and the lost lease, because those are the paths you cannot observe without stopping processes on purpose.

## The decisions this milestone forces

### How many jobs does the worker hold, and what counts as holding?

`JOBQ_CONCURRENCY` bounds "running jobs plus jobs being claimed", in the spec's words. The second half is the one that is easy to miss. A job the server has handed you is leased to you whether or not a goroutine has started on it; if it sits in a local queue behind three running jobs, its lease ticks down with nobody heartbeating it. So the bound has to be taken before the claim, not before the work: wait for one free slot, take every other free slot without waiting, and claim exactly that many.

[errgroup and bounded parallelism](/learn/go/concurrency/errgroup-and-bounded-parallelism) compares the three shapes Go uses for "at most k at a time" and recommends `errgroup` with `SetLimit` as the default. It does not fit here, for two reasons: `SetLimit` blocks the `Go` call, which happens after the claim; and `errgroup.WithContext` cancels every job when one returns an error, whereas a failed job is reported to the server and the others carry on. The lesson's third shape, `golang.org/x/sync/semaphore`, fits: `Acquire(ctx, 1)` waits for one slot and honours cancellation, `TryAcquire(1)` takes another without waiting, and at shutdown `Acquire(ctx, n)` for all n slots is a wait for every job to finish.

### When the process is told to stop, which work stops, and when?

One context cannot express the spec's shutdown, because two kinds of work stop at different times. Claiming stops at the signal. Running jobs keep going, heartbeating and reporting as usual, until they finish or the shutdown timeout runs out. And a claim already on the wire when the signal arrives should be allowed to return, because the server may have granted it: abandoning the response strands those jobs until their leases expire. [Context and cancellation](/learn/go/concurrency/context-and-cancellation) introduced the tool, `context.WithoutCancel` (Go 1.21), which keeps a context's values and drops its cancellation. Draw the tree before you write it: which context does the claim use, which do the jobs use, and what cancels each.

### What does a lost lease mean for the work in flight?

A heartbeat answered with 409 `lease_lost` means the server has decided you are dead. It may already have handed the job to another worker, which is now running it. Delivery is at least once (the spec's non-goals say so) so a duplicate run is allowed; carrying on regardless is not, because every second you keep running is a second of duplicated side effects, and your eventual `complete` will be refused anyway. The worker cancels the handler and reports nothing. That puts an obligation on every handler: it must return promptly when its context is cancelled, which is the subject of the context lesson's section on honouring cancellation.

### Who owns each goroutine, and who waits for it?

Count them in your design before you write them. Per job: the goroutine that runs it, and its heartbeat loop. Per server: the goroutine running `Serve`. For each, name the owner and the line that joins it. The heartbeat loop is the one people forget: if it is still running when the job reports, a late heartbeat can race the `complete` and log a spurious `lease_lost`.

### In what order does each process shut down, and what does each step promise?

The server's order is in the spec and in [concurrency in production](/learn/go/concurrency/concurrency-in-production): stop accepting (the listener is closed, so new connections are refused), report not-ready, let requests in flight finish for up to `JOBQ_SHUTDOWN_TIMEOUT_MS`, then cut off what is left, close the pool and exit 0. That lesson's section on graceful shutdown lists where it usually goes wrong; the one that matters most here is that `http.Server.Shutdown` needs a fresh context, since the one `signal.NotifyContext` gave you is already cancelled. The worker's order mirrors it: stop claiming, drain, time out, cancel what is left, exit 0. [net/http done right](/learn/go/services-in-go/net-http-done-right) covers the server's timeouts, which the spec also requires.

## Working through it

1. **The client and the kinds.** `claim`, `heartbeat`, `complete`, `fail`, each with a 10-second timeout and an `*apiError` that keeps the API's error code; then `handle` for the four kinds, with unusable payloads as permanent failures. Done when table tests of `handle` pass, including a `sleep` that returns at once when its context is cancelled.
2. **`Run` without heartbeats.** The semaphore, the claim loop, a goroutine per job that reports its outcome, the poll wait as a `select` on `ctx.Done()` and a timer. Done when a test against `api.New(memstore.New(…))` behind `httptest.NewServer` runs echo, fail and unknown kinds to the right states, and a test that counts jobs between claim and report never sees more than the concurrency.
3. **Heartbeats and the lost lease.** A ticker at a third of the lease per job, joined before the job reports; on `lease_lost`, cancel the job with a cause. Done when a test whose server answers every heartbeat with 409 sees the job cancelled, its slot freed, and no report sent.
4. **The drain.** Stop claiming on cancellation; acquire every slot under the shutdown timeout; past it, cancel the jobs. Done when one test sees a running job succeed after `Run`'s context is cancelled and another sees a 60-second job left `running` after a 50 ms timeout.
5. **`cmd/jobq-worker`.** Configuration from the environment and `signal.NotifyContext` for SIGTERM and SIGINT. Done when the suite's `KindsTest`, `ConcurrencyTest`, `HeartbeatTest` and `WorkerShutdownTest` pass.
6. **The server's shutdown.** `BeginShutdown`, `Shutdown` with a fresh timeout context, and the cut-off. Done when `ServerShutdownTest` passes.
7. Done for the milestone when `make test` is clean under `-race` and `make conformance M=m4` passes ten times in a row.

### Reading a failing check

One of the traps below produced this:

```text
FAIL: test_runs_up_to_concurrency_jobs_at_once (m4_worker.ConcurrencyTest.test_runs_up_to_concurrency_jobs_at_once)
…
AssertionError: 9 not less than or equal to 3 : with JOBQ_CONCURRENCY=3 the worker never holds more than 3 jobs
```

The test has two views of the worker. From the jobs' own `sleep` results it reconstructs how many ran at once; from `/stats`, polled every 20 ms, it sees how many were `running` on the server, which is to say leased. The first assertion (ran at most 3 at once) passed; the second failed with 9. The message's word "holds" points to the spec's section on the worker, "Bounded concurrency": the worker never holds more than `JOBQ_CONCURRENCY` jobs, running jobs plus jobs being claimed. A worker can obey the bound on running and break it on holding, and only the server's view can tell.

## The traps

Each is one change to a copy of the reference, run against its own unit tests and the suite.

### A worker that bounds running jobs, not held ones

```text
$ diff -u reference/internal/worker/worker.go m4-overclaim/internal/worker/worker.go
…
-		if err := slots.Acquire(ctx, 1); err != nil {
-			break // ctx is done
-		}
-		n := 1
-		for n < w.cfg.Concurrency && slots.TryAcquire(1) {
-			n++
-		}
-		// A claim the server has granted must reach us even if ctx is
-		// cancelled meanwhile, or its jobs would sit out their leases.
+		n := w.cfg.Concurrency
 		jobs, err := w.client.claim(context.WithoutCancel(ctx), n, w.cfg.Lease)
 		if err != nil {
 			w.logger.Warn("claim failed", "error", err)
 		}
-		slots.Release(int64(n - len(jobs)))
 		for _, j := range jobs {
 			running.Go(func() {
+				// the habit: the semaphore bounds the jobs running, not the jobs held
+				if err := slots.Acquire(jobCtx, 1); err != nil {
+					return
+				}
 				defer slots.Release(1)
 				w.process(jobCtx, j)
 			})
```

It is the move the errgroup lesson warns about, an acquire inside the goroutine, applied one level up. Every loop claims a full batch, because the claim no longer waits for a slot. The suite caught it with the failure read in the previous section; the reference's unit test catches it too:

```text
--- FAIL: TestConcurrencyIsBounded (0.17s)
    worker_test.go:157: at most 12 jobs were held at once, want 3 (the concurrency)
```

All twelve jobs were leased within the first few claims. In production, those queued behind the running ones run out their leases unheartbeated, and another worker takes them: one slow job turns a worker into a source of duplicate runs.

### A worker that does not drain

```text
-	jobCtx, cancelJobs := context.WithCancelCause(context.WithoutCancel(ctx))
+	jobCtx, cancelJobs := context.WithCancelCause(ctx)
```

This is the reflex "pass the context down", and it compiles, vets and runs every job to completion until the first SIGTERM. Then the jobs' context is cancelled with the claim loop's, every `sleep` returns at once, `process` sees the cancellation and reports nothing, and the worker exits 0, promptly:

```text
FAIL: test_drains_running_jobs_and_claims_no_more (m4_worker.WorkerShutdownTest.test_drains_running_jobs_and_claims_no_more)
…
AssertionError: 'running' != 'succeeded'
…
 : job member state; job: {'id': '01a26ffc-e9d6-729e-b29c-57533a4491e6', …, 'state': 'running', 'payload': {'ms': 1500, 'kind': 'sleep'}, …, 'lease_expires_at': '2026-12-13T15:20:05.643015Z', …, 'updated_at': '2026-12-13T15:19:35.643015Z'}
```

A clean exit status hides it. The two jobs sit leased for the full 30 seconds and then run again from the start elsewhere. Every deploy restarts every job in flight.

### A server that drops requests in flight

```text
-	shutdownCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), cfg.shutdownTimeout)
+	shutdownCtx, cancel := context.WithTimeout(ctx, cfg.shutdownTimeout)
```

`ctx` is the signal context, already cancelled, so the derived one is too. `Shutdown` closes the listener and returns the context's error on its first check; the code takes that for a timeout and closes the connections:

```text
ERROR: test_finishes_in_flight_requests_and_refuses_new_connections (m4_worker.ServerShutdownTest.test_finishes_in_flight_requests_and_refuses_new_connections)
…
http.client.RemoteDisconnected: Remote end closed connection without response
----------------------------------------------------------------------
Ran 1 test in 0.367s
```

The idle-shutdown and timeout tests still pass with this change: the listener is closed and the exit status is 0, which are the parts people check by hand. Only a request held in flight at the moment of the signal shows it, which is why the suite holds one behind its paused database proxy.

### A worker that keeps working after `lease_lost`

```text
 		case err == nil, ctx.Err() != nil:
-		case isLeaseLost(err):
-			logger.Warn("lease lost: cancelling the job")
-			cancel(errLeaseLost)
-			return
 		default:
 			logger.Warn("heartbeat failed; retrying at the next tick", "error", err)
```

Treating a 409 like a network blip is the natural first draft, and nothing about it fails until a lease is actually lost. The suite stages exactly that: it freezes the worker with SIGSTOP past its 1-second lease, claims the 30-second job as `thief`, sends SIGCONT, and then times how long the worker takes to free its only slot for the next job. Three runs out of three:

```text
FAIL: test_gives_up_a_job_whose_lease_it_lost (m4_worker.HeartbeatTest.test_gives_up_a_job_whose_lease_it_lost)
…
AssertionError: 28.805455641999288 not less than 5 : the worker freed its slot 28.8s after its lease was lost: on a heartbeat answered 409 lease_lost it must cancel the job (SPEC.md, The worker)
----------------------------------------------------------------------
Ran 1 test in 30.055s
```

The reference passes the same test in 1.3 s. The 28.8 s is the rest of the stolen sleep: the worker kept running a job it no longer owned, and only when it ended did the slot come free. Doing the same by hand with a 3-second job and reading the worker's log shows what that looks like from inside:

```text
{"time":"…07:21:33.013…","level":"WARN","msg":"heartbeat failed; retrying at the next tick",…,"error":"409 lease_lost: the worker does not hold a …
… four more of these, one every third of a second …
{"time":"…07:21:34.552…","level":"INFO","msg":"job succeeded",…}
{"time":"…07:21:34.556…","level":"WARN","msg":"reporting the outcome failed: the job is left to its lease",…,"error":"409 lease_lost: the worker …
```

The job ran to the end a second and a half after the server had handed it to `thief`, and the log says "job succeeded" for work the server had already given away. With a real second worker, that is the same job running twice at once. The reference cancels at the first refused heartbeat:

```text
{"time":"…07:21:37.543…","level":"WARN","msg":"lease lost: cancelling the job",…}
{"time":"…07:21:37.543…","level":"WARN","msg":"job cancelled",…,"cause":"lease lost"}
```

Notice what makes the check possible: a stolen job long enough that the difference between "cancelled at the first heartbeat" and "ran to the end" is measured in tens of seconds. An earlier version of the suite stole a 3-second job, and this trap passed it, because the echo behind the orphaned sleep still finished in time. The reference's unit test makes the same choice with a one-minute job, and fails the trap too:

```text
    worker_test.go:217: job 01a26ffe-8b4f-7360-aa1e-9c6efdfc10dc is queued, still not succeeded: …
```

When you write tests of your own for timing-dependent behaviour, size the work so that the wrong behaviour cannot hide inside the timeout.

## Build it first. Then come back.

Stop here until `make test` is clean under `-race` and `make conformance M=m4` passes. What follows is the reference's version, and it reads differently once you have fought the drain yourself.

## Reviewing against the reference

**Two contexts, drawn once.** The first lines of `Run` are the whole of the second decision:

```go repo:capstones/go/reference/internal/worker/worker.go
// Jobs outlive ctx: cancelling it only stops the claiming. They stop
// when they finish, or when the drain below times out.
jobCtx, cancelJobs := context.WithCancelCause(context.WithoutCancel(ctx))
defer cancelJobs(nil)
```

**The bound is taken before the claim.**

```go repo:capstones/go/reference/internal/worker/worker.go
// A slot is held by each running job, and by each job being claimed.
slots := semaphore.NewWeighted(int64(w.cfg.Concurrency))
var running sync.WaitGroup
for ctx.Err() == nil {
	// Wait for a free slot, then take every other free one: the claim
	// asks for that many jobs.
	if err := slots.Acquire(ctx, 1); err != nil {
		break // ctx is done
	}
	n := 1
	for n < w.cfg.Concurrency && slots.TryAcquire(1) {
		n++
	}
	// A claim the server has granted must reach us even if ctx is
	// cancelled meanwhile, or its jobs would sit out their leases.
	jobs, err := w.client.claim(context.WithoutCancel(ctx), n, w.cfg.Lease)
	if err != nil {
		w.logger.Warn("claim failed", "error", err)
	}
	slots.Release(int64(n - len(jobs)))
	for _, j := range jobs {
		running.Go(func() {
			defer slots.Release(1)
			w.process(jobCtx, j)
		})
	}
```

Each job's goroutine holds exactly one slot from claim to report, and gives back the slots the claim did not fill at once. `sync.WaitGroup.Go` (Go 1.25) makes `running` the owner of every job goroutine. The claim's `context.WithoutCancel` is bounded by the client's 10-second request timeout, so "let it finish" cannot become "wait forever".

**The drain is an acquire of every slot.**

```go repo:capstones/go/reference/internal/worker/worker.go
w.logger.Info("draining: waiting for running jobs", "timeout", w.cfg.ShutdownTimeout.String())
// Holding every slot means every job has finished.
drainCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), w.cfg.ShutdownTimeout)
defer cancel()
if err := slots.Acquire(drainCtx, int64(w.cfg.Concurrency)); err != nil {
	w.logger.Warn("drain timed out: cancelling running jobs, which are left to their leases")
	cancelJobs(errShutdownTimeout)
}
running.Wait()
```

The semaphore is the drain's clock as well as its bound: no separate counter of running jobs can drift from it. Note the order after a timeout: cancel, then `running.Wait()`, so `Run` still returns only after every job goroutine has, as its doc comment promises. That relies on handlers honouring cancellation; a handler that ignored its context would hold `Run` open past the timeout.

**One job, two goroutines, both joined before the report.**

```go repo:capstones/go/reference/internal/worker/worker.go
func (w *Worker) process(ctx context.Context, j claimedJob) {
	logger := w.logger.With("job_id", j.ID, "attempt", j.Attempt)
	ctx, cancel := context.WithCancelCause(ctx)
	defer cancel(nil)

	var heartbeats sync.WaitGroup
	heartbeats.Go(func() { w.heartbeat(ctx, j.ID, cancel, logger) })
	result, err := handle(ctx, j)
	stopped := context.Cause(ctx) // non-nil if the job was cancelled before it returned
	cancel(nil)
	heartbeats.Wait()

	if stopped != nil {
		// Reporting would be refused (lease lost) or premature (shutting
		// down): the job is left to its lease, and will run again.
		logger.Warn("job cancelled", "cause", stopped.Error())
		return
	}
```

`WithCancelCause` (Go 1.20) is what lets one `stopped` check cover both reasons a job ends early, and lets the log say which: the heartbeat cancels with `errLeaseLost`, so the line reads `"cause":"lease lost"`. The drain does the same one level up: `jobCtx` is a `WithCancelCause` too, and `cancelJobs(errShutdownTimeout)` makes a job cut off at shutdown log `"cause":"the shutdown timeout ran out"` where a plain cancel would have left only `"context canceled"`, which tells whoever reads the log nothing about why.

**The server's order, with one goroutine and one escape hatch.**

```go repo:capstones/go/reference/cmd/jobq/main.go
logger.Info("shutting down", "cause", context.Cause(ctx).Error(), "timeout", cfg.shutdownTimeout.String())
handler.BeginShutdown()
shutdownCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), cfg.shutdownTimeout)
defer cancel()
if err := srv.Shutdown(shutdownCtx); err != nil {
	logger.Warn("shutdown timed out: abandoning the requests still running", "error", err)
	abandon()
	srv.Close() // its only error would be the listener's, closed already
}
<-served // Serve has returned http.ErrServerClosed
logger.Info("stopped")
return nil
```

`abandon` cancels the `BaseContext` every handler's request context derives from, so handlers still in a query give up their connections before the pool is closed; the pool's own close is then bounded at one second in `run`, because pgx can spend much longer on a connection abandoned mid-query. `<-served` joins the `Serve` goroutine, which is what keeps `main` from returning in the middle of the drain.

**Where you could choose differently: the second signal, and the readiness grace period.** Two things the concurrency-in-production lesson recommends are not in the reference. First, `main` defers the `stop` that `signal.NotifyContext` returned rather than calling it when the first signal arrives, so a second Ctrl-C during a drain is swallowed. Measured on the worker with a 20-second job, a three-second shutdown timeout, and two SIGINTs half a second apart:

```text
exit 0 after 3.016428548 s
…"msg":"draining: waiting for running jobs",…,"timeout":"3s"}
…"msg":"drain timed out: cancelling running jobs, which are left to their leases",…}
…"msg":"job cancelled",…,"cause":"the shutdown timeout ran out"}
```

Calling `stop()` after the first signal would let an impatient operator kill the process at once, at the price of a non-zero exit and jobs cut off mid-run; the reference trades that control for a guaranteed exit 0 within the timeout, which is what the spec asks. Second, the server closes its listener the moment the signal arrives. Behind a Kubernetes Service, endpoints are removed at the same time as the signal is sent, so the lesson's order fails readiness first and keeps serving for a few seconds. The spec requires the immediate close (its suite checks for refused connections), so the reference is right for the spec; in a cluster you would add the grace period, or a `preStop` sleep, and say so in the spec.

### The same milestone in Rust

The [Rust version of this milestone](/learn/rust/capstone/the-worker-and-shutdown) has the same structure: a semaphore of slots taken before the claim, a claim that is not abandoned at shutdown, a drain bounded by the timeout. The difference is how a job is stopped. In Go the handler must notice its context; in Rust the worker races the handler against the heartbeat loop and the abandon token, and the loser is dropped:

```rust repo:capstones/rust/reference/src/worker.rs
let outcome = tokio::select! {
    result = kinds::run(&job) => Outcome::Finished(result),
    () = keep_leased(&*api, job.id, lease) => Outcome::LeaseLost,
    () = abandon.cancelled() => Outcome::Abandoned,
};
```

Dropping a future cancels it at its next `.await`, whether or not its author thought about cancellation, which is why the Rust README spends a paragraph on which futures are safe to drop. Go's cancellation is cooperative, so the burden moves to the handler: a Go handler that never checks `ctx.Done()` runs to the end after its lease is lost, and the worker can only stop waiting for it.

## Self-review checklist

- The claim asks for exactly the number of free slots, and a slot is held from the claim to the report.
- The poll wait is a `select` on `ctx.Done()` and a timer, never a bare sleep.
- The claim in flight at shutdown is allowed to return; its jobs run or drain.
- Jobs run on a context the signal does not cancel; only the drain's timeout does.
- Every job goroutine and every heartbeat goroutine is joined, and `Run` returns only after all of them.
- A `lease_lost` heartbeat cancels the handler at once and nothing is reported for that job.
- Other heartbeat failures are logged and retried at the next tick; reporting failures leave the job to its lease.
- Every handler returns promptly on cancellation, `sleep` included.
- The server passes a fresh, bounded context to `Shutdown`, cancels handlers' base context past it, closes the pool with a bound, and exits 0.
- Both binaries handle SIGTERM and SIGINT, and the server's `Serve` goroutine is joined before `run` returns.
- `go test -race ./...` is clean, and `make conformance M=m4` passes ten times in a row.

## Senior signals

- You bound what a worker holds, not only what it runs, and can explain why a leased job in a local queue is a lease running out.
- You draw the context tree before writing the shutdown: what the signal cancels, what outlives it, what bounds the outliving.
- You treat `lease_lost` as "someone else owns this now" and stop the work, and you know that at-least-once delivery makes duplicates tolerable but not free.
- You make every handler cancellable, because in Go cancellation only happens where the code looks for it.
- You test shutdown with work in flight, since an idle process that exits 0 proves almost nothing.
- You size the work in a timing test so the wrong behaviour cannot hide inside the timeout: a stolen job that runs for seconds, not milliseconds.

## Check yourself

```quiz
- q: |-
    A worker with `JOBQ_CONCURRENCY=3` is changed as below. Nine 400 ms `sleep` jobs are queued. What does the suite's `ConcurrencyTest` report?

    ```text
    -	if err := slots.Acquire(ctx, 1); err != nil { break }
    -	… claim the number of free slots …
    +	jobs, err := w.client.claim(ctx, w.cfg.Concurrency, w.cfg.Lease)
    +	for _, j := range jobs {
    +		running.Go(func() {
    +			if err := slots.Acquire(jobCtx, 1); err != nil { return }
    +			defer slots.Release(1)
    +			w.process(jobCtx, j)
    +		})
    +	}
    ```
  options: ["A deadlock: the claim loop waits on slots the jobs hold", "Nothing: at most three jobs run at once, which is the bound", "More than three jobs held at once, though at most three ran", "More than three jobs ran at once, because claims overlap"]
  answer: 2
  explanation: >-
    The semaphore now bounds running, so the jobs' own timings never overlap by more than three; but nothing stops the loop from claiming again, so the server sees all nine leased (measured: "9 not less than or equal to 3 ... never holds more than 3 jobs"). The spec counts jobs being claimed and waiting as held, because their leases run whether or not they have started. There is no deadlock: the loop never waits on the semaphore at all.
- q: |-
    In the worker's `Run`, one line is changed. What happens when the worker gets SIGTERM with two long jobs running?

    ```text
    -	jobCtx, cancelJobs := context.WithCancelCause(context.WithoutCancel(ctx))
    +	jobCtx, cancelJobs := context.WithCancelCause(ctx)
    ```
  options: ["The jobs are cancelled at once, reported as failed, and retried", "The jobs are cancelled at once, left leased, and the worker exits 0", "The worker waits for the full shutdown timeout, then exits 1", "The jobs finish, then the worker exits 0 within the timeout"]
  answer: 1
  explanation: >-
    jobCtx now inherits the signal's cancellation, so the handlers stop as soon as the claim loop does; process sees the cancellation and reports nothing, the drain finds every slot free, and the worker exits 0 promptly. The jobs stay running on the server until their leases expire and then run again from the start. The suite's drain test reports the job as running where it wants succeeded.
- q: |-
    A server's shutdown passes the signal context to `Shutdown`. A GET is in flight, waiting on the database, when SIGTERM arrives. What does its client get?

    ```text
    ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
    …
    <-ctx.Done()
    shutdownCtx, cancel := context.WithTimeout(ctx, cfg.shutdownTimeout)
    if err := srv.Shutdown(shutdownCtx); err != nil { abandon(); srv.Close() }
    ```
  options: ["A 503, since readiness failed before Shutdown was called", "A connection closed without any response at all", "A 500, since the handler's query is cancelled with the context", "A 200, since Shutdown waits up to the shutdown timeout"]
  answer: 1
  explanation: >-
    shutdownCtx derives from a context that is already cancelled, so Shutdown closes the listener and returns the context's error at its first check instead of waiting. The code then closes every connection, and the in-flight request's client sees the connection drop (measured: RemoteDisconnected, under 0.4 s into the test). Deriving the timeout from context.WithoutCancel(ctx), or from context.Background(), restores the wait.
- q: >-
    A worker treats a 409 `lease_lost` heartbeat like any other heartbeat failure: it logs and retries at the next tick. Which consequence should the review comment lead with?
  options: ["The heartbeat retries extend the stolen lease back to this worker", "The job is reported twice, so the server double-counts it", "The worker's log fills with warnings every third of a lease", "The job keeps running while another worker runs it too"]
  answer: 3
  explanation: >-
    Once the lease is lost the server may have handed the job to someone else, so carrying on duplicates the work and its side effects; measured, the original worker ran the job to the end after it had been handed to another and logged "job succeeded" before its complete was refused with 409. The server refuses both the heartbeats and the report, so nothing is double-counted or re-leased; the warnings are a symptom, not the harm. The suite's lost-lease test fails such a worker because it also holds its slot: the next job waited 28.8 s.
- q: >-
    A reviewer proposes replacing the worker's semaphore with `errgroup.WithContext` and `SetLimit(concurrency)`, calling `g.Go` for each claimed job. What is the strongest objection?
  options: ["errgroup cannot be used from a loop that runs until shutdown", "It bounds started jobs, not claims, and one error cancels all", "errgroup's goroutines cannot be joined during the drain", "SetLimit allocates a goroutine per job, which costs too much here"]
  answer: 1
  explanation: >-
    g.Go blocks only once the limit is reached, after the claim has already leased the jobs, so the claim size is still unbounded unless you count slots separately. And WithContext cancels the group's context when any function returns an error, but a failed job is an ordinary outcome reported to the server, not a reason to stop the others. errgroup's Wait does join its goroutines, and per-job goroutines are cheap; neither is the problem.
```
