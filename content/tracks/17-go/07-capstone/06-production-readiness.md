---
slug: production-readiness
title: "Milestone 5: production readiness, measured"
description: The jobq service made operable and then measured - slog lines that carry the request id, metrics labelled by route template, configuration refused at start-up, liveness against readiness, a static image on distroless, a load test, a CPU profile read to one finding, and the profiling note that closes the Go track.
minutes: 30
difficulty: hard
tags: [go, golang, capstone, slog, prometheus, configuration, health-checks, docker, distroless, pprof, profiling, load-testing]
---
After milestone 4 the service is correct: the suite cannot tell it from the reference. Milestone 5 asks whether someone other than you could run it. At three in the morning, with a page saying claims are slow, can the on-call engineer find one request's log lines, see which route is slow on a dashboard that does not fall over, trust that the process refused a bad deploy instead of limping, and know whether restarting it would help? Then the milestone turns from operating the service to measuring it: an image, a load test, a profile, and a written finding.

The traps below are each a one-line change, and each passes every earlier milestone.

It is checked by the suite's milestone 5 (metrics, logs, configuration, errors that leak nothing), and by `make lint` with the starter's `staticcheck.conf` deleted, since no `TODO` should remain:

```bash
make conformance M=m5
rm staticcheck.conf && make lint
```

The image, the load test, the profile and the note are yours; nothing checks them but you and a reviewer. The reference passes m5's nine tests in 1.5 s (Go 1.27.5, Postgres 17.11 in Docker, a 32-thread Ryzen 9 9950X3D under WSL2). Expect **six to ten hours**: about half for the code, half for the measuring and the note. That is an estimate; a first profile always takes longer to read than to take.

## The decisions this milestone forces

### How does every log line written for a request learn the request's id?

Passing the id to every function that might log does not survive the first refactor. The `slog` answer is a `Handler` that wraps the real one and reads the id from the context each record is logged with, so any `logger.InfoContext(ctx, …)` deep in a store carries it for free. The cost is discipline: a line logged without the request's context has no id. [Configuration, logging and observability](/learn/go/services-in-go/configuration-logging-and-observability) covers `slog`'s handler model and shows that wrapper, a small handler that reads the request id from the context.

### What may a metric label hold?

Every distinct combination of label values is a time series that Prometheus keeps in memory, which is why the spec forbids the raw path: `/v1/jobs/{id}` with a real id is one series per job. Go 1.23 gave you the template for free: `Request.Pattern`, set by the `ServeMux` as it routes. The trap is where you read it, after the mux has run, on the same `*http.Request` the mux saw.

### When does a bad configuration fail?

At start-up, before the listener opens, with every problem at once and each naming its variable, and never printing the database password. A value checked lazily (a timeout parsed on the first query) turns a typo in a deploy into a crash an hour later, under load. Collecting errors instead of returning the first is `errors.Join` (Go 1.20), which returns nil when there were none; the observability lesson's section on one `Config` parsed at the edge builds exactly this.

### What does each health endpoint promise, and who acts on it?

`/healthz` answers "is the process alive"; a platform that gets "no" restarts it. `/readyz` answers "should this replica get traffic now"; "no" takes it out of the load balancer, nothing more. A restart cannot fix a database outage, so `/healthz` must not touch the database, while `/readyz` must, with the store's timeout, and must also say no while the server drains. The observability lesson's section on health and readiness cites the Kubernetes probe documentation's warning that careless liveness probes cause cascading failures, which is what the first mistake produces.

### What goes into the image?

The binary and almost nothing else: a static build (`CGO_ENABLED=0`), a distroless base with CA certificates, time zone data and a non-root user, and an exec-form `ENTRYPOINT` so that the process is PID 1 and receives Docker's SIGTERM. [Shipping Go binaries](/learn/go/performance-and-production/shipping-go-binaries) compares `scratch`, distroless and Alpine on exactly those axes.

## Working through it

1. **Configuration.** `env.Reader` (every method returns a usable value and records what was wrong), then both mains read every variable through it. Done when the server, given three bad values, prints all three and exits non-zero:

    ```text
    $ env -i DATABASE_URL='postgres://jobq:hunter2@127.0.0.1:5440/jobq' JOBQ_ADDR=nonsense \
        JOBQ_LOG_LEVEL=loud JOBQ_DB_TIMEOUT_MS=1.5 ./bin/jobq; echo "exit $?"
    jobq: invalid configuration:
    JOBQ_LOG_LEVEL: must be debug, info, warn or error, not "loud"
    JOBQ_DB_TIMEOUT_MS: must be an integer from 1 to 60000, not "1.5"
    JOBQ_ADDR: address nonsense: missing port in address
    exit 1
    ```

2. **Logs.** `slog.NewJSONHandler` on stdout, the request-id handler around it, one access line per request with `duration_ms` as a number, every 5xx logged once at level error with its cause, and a handler's panic turned into one of those 5xx rather than a dropped connection. Done when `LogTest` and `InternalErrorTest` pass.
3. **Metrics.** A registry of the server's own, the four metrics the spec lists, labels from `r.Pattern`. Done when `MetricsTest` passes.
4. **Lint.** Delete `staticcheck.conf`; `make lint` clean.
5. **The image.** `make image`, run it, stop it. Done when `docker stop` gets exit status 0.
6. **Load, profile, note**, as described below.

### Reading a failing check

Not every message in the suite is a sentence. One trap below produced this:

```text
FAIL: test_http_metrics_use_route_templates (m5_production.MetricsTest.test_http_metrics_use_route_templates)
----------------------------------------------------------------------
Traceback (most recent call last):
  File "/…/capstones/conformance/m5_production.py", line 96, in test_http_metrics_use_route_templates
    self.assertGreaterEqual(delta(req, method="POST", route="/v1/queues/{queue}/jobs", status="201"), 2)
AssertionError: 0.0 not greater than or equal to 2
```

When the assertion has no message, the traceback's last frame is the message. Line 96 asks how much `jobq_http_requests_total` with `route="/v1/queues/{queue}/jobs"` grew across two enqueues, and the answer was zero: the counter grew, under some other label value. The literal `{queue}` in the expected label leads to the spec's Metrics section: `route` is the endpoint's path template exactly as written in the spec, never the actual path.

## The traps

**A route label read from the path.**

```text
-		route := routeLabel(r.Pattern) // set by the mux as it routed r
+		route := r.URL.Path
```

Besides the failure above, measured with the same 1,000 enqueue-claim-complete cycles from `load.py` against a fresh server each time:

```text
reference:   after 1,000 cycles: 60 series, 14683 bytes per scrape
path label:  after 1,000 cycles: 15045 series, 1956252 bytes per scrape
```

The reference's 60 are four routes times 15 series (a counter, and a histogram's 11 buckets, `+Inf`, `_sum` and `_count`). The path label adds 15 series for every job's `complete`. At a million jobs a day, that is fifteen million new series a day from one replica: the monitoring falls over before the service does.

**An access log written without the request's context.**

```text
-		s.logger.LogAttrs(r.Context(), slog.LevelInfo, "request",
+		s.logger.LogAttrs(context.Background(), slog.LevelInfo, "request",
```

```text
FAIL: test_server_logs_json_lines_with_request_ids (m5_production.LogTest.test_server_logs_json_lines_with_request_ids)
AssertionError: after 5s: no log line carries request_id 'm5-request-6rlra8sdaiqq':
```

The handler cannot add what the context does not carry. `InternalErrorTest` still passed: the 5xx path logs with the request's context, so the id survives on the lines for failed requests and is missing from the one line every request writes.

**A liveness check that pings the database.**

```text
 func (s *Server) healthz(w http.ResponseWriter, r *http.Request) error {
+	if err := s.store.Ping(r.Context()); err != nil {
+		return fmt.Errorf("%w: %w", errNotReady, err)
+	}
```

```text
FAIL: test_a_lost_database_leaks_nothing_and_is_logged (m5_production.InternalErrorTest.test_a_lost_database_leaks_nothing_and_is_logged)
AssertionError: GET /healthz answered 503, want 200. Body: {"error":{"code":"unavailable","message":"the database is not reachable"}}
```

Wired to a liveness probe, a database blip now restarts every replica at once, and they come back to the same unreachable database.

## The image

Build the reference's `Dockerfile` as committed (`make image` tags it `jobq-go`; here it was tagged with a name of the lesson's own, on a shared machine). Both bases are pinned by digest, so the build uses the same bytes every time:

```text
$ docker build --progress=plain -t author-go-capstone-b-jobq .
…
#5 [stage-1 1/2] FROM gcr.io/distroless/static-debian13:nonroot@sha256:8ce6dd87e982…
#6 [build 1/6] FROM docker.io/library/golang:1.27.1-trixie@sha256:8f58fd67ea07…
…
#12 [build 6/6] RUN CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o /out/ ./cmd/...
#12 DONE 5.3s
…
$ docker image inspect author-go-capstone-b-jobq --format 'size={{.Size}} user={{.Config.User}} entry={{.Config.Entrypoint}}'
size=35592659 user=65532 entry=[/usr/local/bin/jobq]
$ docker save author-go-capstone-b-jobq | gzip -c | wc -c
8958719
```

35.6 MB unpacked, 9.0 MB compressed for the registry. Of that, 20.8 MB is the layer with the two binaries (13.7 MB for `jobq`, which carries pgx and the Prometheus client, and 7.1 MB for `jobq-worker`), 4.4 MB is time zone data, and the rest is distroless. `go version` on the copied binary says `go1.27.1`: the pin fixes the compiler too, which is the point of a pin and also its cost, as the review below says. Run against a real database and stopped:

```text
$ docker run -d --name author-go-capstone-b-run --network host -e DATABASE_URL=… -e JOBQ_ADDR=127.0.0.1:18555 author-go-capstone-b-jobq
$ curl -s http://127.0.0.1:18555/readyz
{"status":"ok"}
$ docker stop author-go-capstone-b-run        # SIGTERM to PID 1, which is jobq itself
$ docker inspect author-go-capstone-b-run --format 'exit={{.State.ExitCode}}'
exit=0
$ docker logs author-go-capstone-b-run
{"time":"…15:24:08.668…","level":"INFO","msg":"listening","addr":"127.0.0.1:18555"}
{"time":"…15:24:10.649…","level":"INFO","msg":"request","method":"GET","path":"/readyz","route":"/readyz","status":200,"duration_ms":0.931179,"request_id":"7793d617-…"}
{"time":"…15:24:10.797…","level":"INFO","msg":"shutting down","cause":"terminated signal received","timeout":"10s"}
{"time":"…15:24:10.797…","level":"INFO","msg":"stopped"}
```

`docker stop` returned in 0.2 s. A shell-form `ENTRYPOINT` would have needed a shell, which distroless does not have, and with one the shell would have been PID 1 and the SIGTERM would not have reached `jobq`.

## The load test and the profile

`conformance/load.py` sends operations at a fixed rate from a bounded pool of keep-alive connections; `--mode cycle` enqueues, claims and completes, so claims contend for rows. It refuses more than 1,000 operations a second or two minutes: it finds where the time goes, not how far the service scales.

The reference has no profiling endpoint, and should not have one on its API listener. Add one on a loopback address of its own, as the observability lesson's section on pprof recommends; this is what this lesson added to a scratch copy of `cmd/jobq`:

```go
// servePprof serves the runtime's profiles on addr, which should be a
// loopback address: they are for an operator, never for the API's clients.
// It runs for the life of the process.
func servePprof(addr string, logger *slog.Logger) {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /debug/pprof/", pprof.Index)
	mux.HandleFunc("GET /debug/pprof/profile", pprof.Profile)
	mux.HandleFunc("GET /debug/pprof/symbol", pprof.Symbol)
	srv := &http.Server{Addr: addr, Handler: mux, ReadHeaderTimeout: 5 * time.Second}
	if err := srv.ListenAndServe(); err != nil {
		logger.Warn("pprof listener stopped", "error", err)
	}
}
```

and, in `run`, right after the logger is built:

```go
if addr := getenv("JOBQ_PPROF_ADDR"); addr != "" {
	go servePprof(addr, logger) // process-lifetime, on purpose
}
```

Then, in three terminals: the server; the load (`python3 load.py --url http://127.0.0.1:18554 --rate 300 --duration 30 --threads 16 --mode cycle`, 900 requests a second); and five seconds in, a 20-second CPU profile:

```bash
curl -s -o cpu.pprof "http://127.0.0.1:18556/debug/pprof/profile?seconds=20"
go tool pprof -top -cum ./bin/jobq cpu.pprof
```

What to look at, in order. **load.py's warning line**: if it reports operations started late, the generator fell behind and its latencies understate the server's. **The status line**: any non-2xx makes the run worthless. **`process_cpu_seconds_total` from `/metrics`** before and after: CPU per request, the number a change must move. **The profile's total samples against its duration**: 50% means half a core on average. **`-top` sorted by `flat`, then by `-cum`**: the first says which functions burn the CPU, the second whose request they burn it for, as the track's [profiling lesson](/learn/go/testing-and-tooling/fuzzing-benchmarks-and-profiling) showed with runtime functions that hide their caller. **The GC's share** (`runtime.gcBgMarkWorker`): if it is large, allocation is the finding, and the [garbage collector lesson](/learn/go/performance-and-production/memory-and-the-garbage-collector) is the next read.

The machine you measure on matters, and if it is shared it matters more. This lesson's measurements ran on a 32-thread machine that other builds were using, with load averages from 3 to 19 during the runs; the load average was recorded before and after every run, and every load and profile number in the note below is a range over repeated runs, never one run.

### The profiling note

Write one page and commit it beside the code. Five headings:

1. **Setup.** Machine, versions, what else was running, the exact commands.
2. **What I measured.** Throughput, latency percentiles per endpoint, CPU per request, each as a range over at least three runs.
3. **Where the time goes.** The profile's top entries, flat and cumulative, grouped into what you own and what the runtime or a library spends for you.
4. **One finding.** A claim of the form "X costs Y because Z", and the experiment that tested Z, including any that ruled an explanation out.
5. **What I would change**, what it would cost, and what I would measure to know it worked.

One finding, tested, beats five observations. The reference's profile, and a note written from it, follow the marker.

## Build it first. Then come back.

Stop here until `make conformance M=m5` passes, `make lint` is clean without `staticcheck.conf`, your image runs, and your note has a finding with an experiment behind it.

## Reviewing against the reference

**The request id is added by a handler, once.**

```go repo:capstones/go/reference/internal/api/observe.go
func (h requestIDHandler) Handle(ctx context.Context, rec slog.Record) error {
	if id, ok := ctx.Value(requestIDKey{}).(string); ok {
		rec.AddAttrs(slog.String("request_id", id))
	}
	return h.Handler.Handle(ctx, rec)
}
```

`WithAttrs` and `WithGroup` re-wrap the result, so a `logger.With(…)` derived from it keeps adding the id. Any line logged with a request's context carries it; any other line does not, and that is the rule a reviewer checks for.

**The route label comes from the router.**

```go repo:capstones/go/reference/internal/api/observe.go
func routeLabel(pattern string) string {
	if _, path, ok := strings.Cut(pattern, " "); ok {
		pattern = path
	}
	if pattern == "/" { // the catch-all for unknown paths
		return "unmatched"
	}
	return pattern
}
```

`observe` wraps the whole mux and calls this after `next.ServeHTTP` returns, so `r.Pattern` has been set; the 405 catch-alls are registered on each known path, which is how a 405 gets its path's template, as the spec requires.

**Readiness checks what traffic needs, and stops at the drain.**

```go repo:capstones/go/reference/internal/api/handlers.go
func (s *Server) readyz(w http.ResponseWriter, r *http.Request) error {
	if s.draining.Load() {
		return errShuttingDown
	}
	if err := s.store.Ping(r.Context()); err != nil {
		return fmt.Errorf("%w: %w", errNotReady, err)
	}
	writeJSON(w, http.StatusOK, map[string]string{"status": "ok"})
	return nil
}
```

**A panic is a 500 like any other.** `net/http` recovers a handler's panic itself, but only to drop the connection and print to its own logger: no response, no access line, no metric. The reference recovers inside `observe` instead:

```go repo:capstones/go/reference/internal/api/observe.go
err := fmt.Errorf("handler panicked: %v\n%s", v, debug.Stack())
if !w.started {
	s.writeError(w, r, err) // logs it, as it logs every 5xx
	return
}
```

A scratch copy whose `/healthz` writes to a nil map, asked once with `X-Request-Id: panic-demo-1`, left exactly what an on-call engineer needs:

```text
HTTP/1.1 500 Internal Server Error
{"error":{"code":"internal","message":"internal error"}}
jobq_http_requests_total{method="GET",route="/healthz",status="500"} 1
{…,"level":"ERROR","msg":"request failed","status":500,"error":"handler panicked: assignment to entry in nil map\ngoroutine 20 [running]:\nruntime/debug.Stack()…","request_id":"panic-demo-1"}
{…,"level":"INFO","msg":"request","method":"GET","path":"/healthz","route":"/healthz","status":500,"duration_ms":0.280603,"request_id":"panic-demo-1"}
```

A handler that had already started its response gets its connection dropped instead, after the same logging.

**Where you could choose differently.** `/metrics` is served on the API's own listener, because the spec puts it there; the observability lesson recommends an internal port that the load balancer does not route, which is what a real deployment would want. And the pins: pinning both bases by digest makes a build reproducible, but it also freezes the compiler, and this one is frozen at Go 1.27.1 while the course's own toolchain is 1.27.5. Patch releases, security fixes included, now reach the image only when someone moves the pin, so a pin needs an owner or a bot.

**The profile, and a note written from it.** Here is the note this lesson's measurements support, as an example of the form.

> **Setup.** The reference with a loopback pprof listener added, Go 1.27.5, pgx 5.13.0, Postgres 17.11 in Docker on the same host; a shared 32-thread Ryzen 9 9950X3D under WSL2, measured in two sessions: a busy one (load average 7 to 19), on the reference before its panic recovery and `duration_ms` landed, and a quiet one (3 to 6) on the final code. `load.py --rate 300 --duration 30 --threads 16 --mode cycle`; a 20 s CPU profile from 5 s in.
>
> **What I measured.** 900 requests a second, all 2xx. Busy, four runs: p50 3.9 to 4.9 ms for enqueue, 6.2 to 8.0 ms for claim, 6.0 to 6.8 ms for complete; two runs warned that up to 205 of 9,000 operations started late. Quiet, three runs: p50 2.1 to 2.6, 4.4 to 5.1 and 3.9 to 4.3 ms. Server CPU 14.9 to 19.0 s per 27,000 requests across both, about 0.6 ms each. CPU ignores the generator and the neighbours, so I trust it most.
>
> **Where the time goes.** Eight profiles agreed: `runtime.futex` 27 to 35% flat, network system calls 20 to 27%, `runtime.findRunnable` 20 to 28% cumulative. The garbage collector was at most 1.6% (263 MB allocated in 30 s, about 10 KB a request), JSON decoding 6 to 12%. The CPU is spent putting goroutines to sleep on the network and waking them.
>
> **One finding.** Hypothesis 1: idle Ps spinning on a 32-thread machine. With `GOMAXPROCS=4`, CPU was 16.9 and 17.1 s, unchanged, the profile had the same shape, and p99 was worse in both runs: ruled out. Hypothesis 2: the cost is per round trip to Postgres. `complete` makes four (`BEGIN`, `SELECT … FOR UPDATE`, `UPDATE`, `COMMIT`). A scratch copy whose `complete` tries one conditional `UPDATE … RETURNING` first, falling back to the locking path when it matches nothing, passed the store contract. Server CPU fell to 12.7 to 15.1 s (busy, three runs) and 12.9 to 13.0 s (quiet, three runs), and `Store.Complete` from 7.5 to 14.8% of samples to 3.8 to 5.5%. That part holds: CPU is round-trip bound. Latency does not tell the same story. In the busy session `complete`'s p50 fell to 4.3 to 4.7 ms; in the quiet one it did not move (4.3 ms), and enqueue and claim, which the change does not touch, rose to 4.1 and 6.2 ms. I cannot explain that from the profile, so I claim the CPU result only. Next I would read latency from the server's own histogram, which leaves out the generator.
>
> **What I would change.** The hot single-job transitions as one statement each, starting with `heartbeat`, which every running job sends three times a lease. The cost is the transition rules restated in SQL, which milestone 3 chose not to do; I would keep the locking path for the refusals so that `lease_lost` and `not_found` stay in package `job`, and run the store contract against both paths. I would also watch transactions per second in `pg_stat_database`.

That is milestone 3's design trade (rules in Go, at the price of round trips) coming back as a number, and a second session that confirmed only half of the first: the reason a note says how many runs, when, and on what. The [scheduler lesson](/learn/go/performance-and-production/the-scheduler-in-production) explains why: on network I/O a goroutine parks and its thread moves on, and each park and wake is runtime work.

### The same milestone in Rust

The [Rust version](/learn/rust/capstone/production-readiness) makes the same choices about labels, logs and health. Both images pin their bases by digest. They differ in a way the languages force: the Rust binaries link glibc, so the runtime base is distroless's `cc` variant rather than `static`:

```dockerfile repo:capstones/rust/reference/Dockerfile
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:54df941ed0d06a1bd95ef5e0ce391fd8d9f94b64782dc9a60062727849ee3f97
```

Go's `CGO_ENABLED=0` removes the libc question entirely, which is why `static` is enough; Rust would need a musl target to do the same, and its reference does not.

## Self-review checklist

- Every variable both programs read is validated at start-up, all problems are reported together, each names its variable, and no message contains the password.
- Every log line is one JSON object on stdout with a level; every line logged for a request carries its `request_id`.
- Each 5xx is logged once, at level error, with the cause; the client sees fixed text.
- Metric labels are templates, `unmatched` and status codes; nothing a client chooses becomes a label value.
- Metrics live on a registry the server owns, so tests do not share counters.
- `/healthz` touches nothing; `/readyz` pings the database under the store's timeout and fails while draining.
- The image is a static binary on a distroless base, runs as non-root, has an exec-form entrypoint, and exits 0 on `docker stop`.
- Profiling endpoints, if any, listen on loopback only.
- Your load-test numbers are ranges over at least three runs, with the machine and its load stated.
- Your note has one finding, an experiment that tested it, and the change you would make.
- `make lint` is clean without `staticcheck.conf`, and all four milestones of the suite pass ten times in a row.

## What you can do now, and where to go next

You have built, on your own machine, a service with a state machine that rejects invalid transitions, an HTTP contract with precise errors, claims that two workers cannot share, idempotency that holds under concurrency, a worker that drains and gives up leases cleanly, two processes that shut down in order, and the logs, metrics, image and profile that let someone else run it. The track taught each of those alone; the capstone made you take them together and defend them in review.

From here, three directions. The [Rust track](/learn/rust) teaches the same service in a language whose type system and cancellation model change half of these decisions; reading its capstone beside yours is the fastest way to see which of your choices were Go's and which were yours. The [System Design](/learn/system-design) track takes the job queue up a level: [queues and async processing](/learn/system-design/building-blocks/queues-and-async-processing) compares logs, brokers and managed queues, and traces the leases and dead-letter queues you have just built through their general form. And the [Ascend case study](/learn/case-study-ascend) reads a production codebase you did not write, this platform's own, including [how it is built and deployed](/learn/case-study-ascend/shipping/build-and-deploy).
## Senior signals

- You make the request id a property of the context and the logging handler, and review for lines logged without the context.
- You treat label cardinality as a cost you can compute before shipping, and take route labels from the router.
- You fail a bad configuration at start-up, all at once, by name, without the secret.
- You keep liveness free of dependencies and put them in readiness, because the platform acts differently on each.
- You read a profile by grouping it into your code and the costs the runtime pays for you, and test a hypothesis before writing the finding.
- You state the machine, its load and the spread of repeated runs with every number, and say when a measurement ruled an idea out.

## Check yourself

```quiz
- q: |-
    The access-log middleware is changed as below. After 1,000 enqueue-claim-complete cycles, what does `/metrics` look like?

    ```text
    -		route := routeLabel(r.Pattern) // set by the mux as it routed r
    +		route := r.URL.Path
    ```
  options: ["About 1,000 series, one counter per job's complete path", "No HTTP series, since an unknown label value is dropped", "The same 60 series, since the histogram buckets are shared", "About 15,000 series, a counter and a histogram per path"]
  answer: 3
  explanation: >-
    Each complete has its own path, so each creates a counter series and a histogram's 14 series (11 buckets, +Inf, _sum, _count): measured, 15,045 series and a 1.96 MB scrape, against 60 series for the route-template version. Prometheus keeps every series in memory, which is why the spec forbids the raw path and why the suite checks that no label holds a job id.
- q: >-
    A server reads `JOBQ_DB_TIMEOUT_MS` the first time a store method runs, and exits with an error if it is not an integer. What does the suite's `ConfigTest` report for `JOBQ_DB_TIMEOUT_MS=1.5`?
  options: ["That the server was still running when it should have refused", "That the server exited 0 instead of a non-zero status", "Nothing: the server exits non-zero and names the variable", "That the message printed the database password"]
  answer: 0
  explanation: >-
    The test starts the server and waits for it to exit; a server that validates lazily starts, listens and waits for a request that never comes, so the test fails, as measured, with "JOBQ_SERVER_CMD was still running after 10s; it should have refused its configuration". The rule is to validate every variable before listening, and report all the problems together.
- q: >-
    A deploy wires `/healthz` to a Kubernetes liveness probe and `/readyz` to a readiness probe. A change makes `/healthz` ping the database too. What happens during a two-minute database outage?
  options: ["Every replica is restarted, then restarted again until it recovers", "Only the replica whose ping failed first is restarted", "Nothing changes, because readiness already reported the outage", "Every replica is taken out of the load balancer, then returns"]
  answer: 0
  explanation: >-
    A failed liveness probe restarts the container, and a database outage fails every replica's ping at once, so all of them restart, come back to the same unreachable database, and restart again. Removing replicas from the load balancer is what readiness does, and it is the right response; liveness should check only that the process can answer.
- q: >-
    A CPU profile of the server at 900 requests a second shows `runtime.futex` 28% flat, network system calls 22%, `runtime.findRunnable` 25% cumulative, and the garbage collector under 2%. Which next step does the evidence support?
  options: ["Add a sync.Pool for the request and response buffers", "Lower GOMAXPROCS so fewer threads spin looking for work", "Cut the database round trips each request makes", "Raise GOGC so the collector runs less often"]
  answer: 2
  explanation: >-
    The CPU goes to parking goroutines on the network and waking them, which scales with blocking round trips per request. Measured, a one-statement complete cut CPU from 14.9 to 19.0 s to 12.7 to 15.1 s per run. GOMAXPROCS=4 left CPU unchanged and the profile's shape the same, and with the collector under 2%, GOGC and pooling would move almost nothing.
- q: |-
    A reviewer reads this change to the access log. Which consequence matters?

    ```text
    -		s.logger.LogAttrs(r.Context(), slog.LevelInfo, "request",
    +		s.logger.LogAttrs(context.Background(), slog.LevelInfo, "request",
    ```
  options: ["The access line loses its request_id, so lines cannot be joined", "The access line can be written twice when the handler returns an error", "The log level is fixed at info, so JOBQ_LOG_LEVEL no longer applies", "The access line is written after the response, so its duration is wrong"]
  answer: 0
  explanation: >-
    The request-id handler reads the id from the context each record is logged with; with context.Background() there is none, so the one line every request writes no longer carries it (the suite reports "no log line carries request_id"). The level, the timing and the count of lines are unchanged.
```
