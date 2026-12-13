# `jobq` specification

`jobq` is a durable job queue with an HTTP API, backed by Postgres, plus a worker that claims jobs and
runs them. You build it in two programs:

- `jobq`, the server: the HTTP API and the only process that talks to Postgres.
- `jobq-worker`, the worker: claims jobs from one queue over HTTP and runs them with bounded concurrency.

This document is the contract. The conformance suite in `conformance/` checks it from the outside (it
only speaks HTTP, starts processes and sends signals), so anything this document leaves open is yours to
decide, and anything it pins down is checked. Where a sentence says **must**, a test depends on it.

Contents: [Concepts](#concepts) · [The job resource](#the-job-resource) · [Requests and errors](#requests-and-errors) ·
[Endpoints](#endpoints) · [Leases, retries and expiry](#leases-retries-and-expiry) ·
[The server process](#the-server-process) · [The worker](#the-worker) · [Metrics](#metrics) ·
[Non-goals](#non-goals) · [Milestones](#milestones)

## Concepts

A **job** is a JSON payload on a named **queue**, with a **state**:

```
               cancel
 cancelled ◀────────── queued ◀─────────────────┐
                         │                      │ fail with attempts left
                         │ claim                │ (ready again after a backoff)
                         ▼                      │
            ┌────────▶ running ─────────────────┘
            │            │  │
            └────────────┘  │ complete
  claim after the lease     ├───────────▶ succeeded
  expired (attempts left)   │
                            │ fail without retry or attempts left,
                            └───────────▶ dead
                              or the lease expired on the last attempt
```

- `queued`: waiting. Ready to be claimed once its `run_at` has passed.
- `running`: a worker holds a **lease** on it until `lease_expires_at`. The worker extends the lease with
  heartbeats and ends it with `complete` or `fail`. A worker that stops heartbeating is presumed dead
  when the lease expires, and the job is handed to another worker.
- `succeeded`, `dead` and `cancelled` are **terminal**: nothing moves a job out of them.

Every hand-over to a worker is an **attempt**. A job has at most `max_attempts` attempts. A failed attempt
with attempts left puts the job back in `queued` with a delay that doubles each time (**backoff**).

Delivery is **at least once**: a job can run more than once (a worker can finish the work and crash before
it reports, or lose its lease while still running). See [Non-goals](#non-goals) for what that asks of a
handler.

## The job resource

Every job is returned as one JSON object with exactly these 14 members, always present:

| Member | Type | Meaning |
|---|---|---|
| `id` | string | A UUID, lowercase, hyphenated (`0190f5c2-…`). The server chooses it. |
| `queue` | string | The queue's name. |
| `state` | string | `queued`, `running`, `succeeded`, `dead` or `cancelled`. |
| `payload` | object | The JSON object given at enqueue, returned with the same value (see [JSON values](#json-values)). |
| `result` | any JSON or `null` | What `complete` reported, likewise. `null` unless `state` is `succeeded` (and `null` if `complete` sent none). |
| `last_error` | string or `null` | The error of the most recent failed attempt, `null` if no attempt has failed. It is kept when the job is later retried or succeeds. |
| `attempt` | integer | How many times the job has been handed to a worker. `0` until the first claim. |
| `max_attempts` | integer | 1 to 20. |
| `priority` | integer | -100 to 100. Higher runs first. |
| `run_at` | time | Not claimed before this. |
| `lease_expires_at` | time or `null` | When the current lease ends. Non-null exactly when `state` is `running`. |
| `worker` | string or `null` | Who holds the lease. Non-null exactly when `state` is `running`. |
| `created_at` | time | When the job was enqueued. |
| `updated_at` | time | When anything about the job last changed (including a heartbeat). |

**Times** are RFC 3339 strings in UTC with a `Z` suffix, for example `2026-03-01T12:00:00.123456Z`. The
server records every time at **microsecond** precision (Postgres's precision), and it may print fewer
fractional digits when the trailing ones are zero (`…:00Z`, `…:00.5Z`). All the times written by a
single operation come from **one reading of the clock**, so these hold exactly, to the microsecond:

- after enqueue without `run_at`: `run_at == created_at == updated_at`;
- after a claim or heartbeat: `lease_expires_at == updated_at + lease_seconds`;
- after a fail that retries: `run_at == updated_at + backoff(attempt)`.

A time the server **accepts** (`run_at`) is RFC 3339 with an upper-case `T` and either `Z` or a numeric
offset (`+02:00`); it must be accepted with any number of fractional digits, and is truncated to the
microsecond. Whether a lower-case `t` or `z`, or a leap second (`23:59:60Z`), is accepted is left open:
the suite tests neither, so use your language's standard parser as it is.

**JSON values.** `payload` and `result` are stored as JSON and come back with the **same value**, not
the same bytes: key order and whitespace may change, and so may the spelling of a number (`1e2` may come
back as `100`), but not its value. Numbers are not rounded to 64-bit floats: a 30-digit integer or a
decimal with 25 significant digits comes back exactly. (Postgres's `jsonb` keeps numbers exactly; a
store that decodes JSON into native numbers must use arbitrary precision.) A string containing the
character `\u0000` may be refused with 400 (`jsonb` cannot store it).

## Requests and errors

### Bodies

Request and response bodies are JSON. A request body:

- must be sent with `Content-Type: application/json` (parameters such as `; charset=utf-8` are allowed;
  the media type is case-insensitive). Otherwise, including when the header is missing: **415**
  `unsupported_media_type`. Endpoints that take no body (`GET`, `DELETE`) ignore the body and its type.
- must be at most **64 KiB** (65,536 bytes). Larger: **413** `payload_too_large`. A body of exactly
  65,536 bytes is accepted.
- must be a single JSON object with no trailing data. Members not listed for the endpoint are an error
  (no silent ignoring; names are case-sensitive, so `"Payload"` is not `payload`), as are members of the
  wrong JSON type, and a member of the request object named twice (`{"payload": {}, "payload": {}}`):
  which of the two counts would depend on the parser. (Duplicate names inside `payload` or `result` are
  left open; the suite does not send them.) A member that this document calls
  optional may be absent or `null`, which mean the same thing. A required member that is absent or `null`
  is an error. Integers must be JSON integers (`5`, not `5.0` or `"5"`). All of these: **400**
  `invalid_request`.

Responses that have a body have `Content-Type: application/json` (except `/metrics`).

### Names and limits

| Thing | Rule |
|---|---|
| queue name (in paths) | matches `^[a-z0-9][a-z0-9_-]{0,62}$` (1 to 63 characters) |
| `worker` | a string of 1 to 128 bytes |
| `Idempotency-Key` header | 1 to 128 characters, each visible ASCII (`0x21` to `0x7E`); empty means none |
| `X-Request-Id` header (accepted) | 1 to 128 characters from `A-Z a-z 0-9 . _ -` |
| `max_attempts` | integer 1 to 20, default 5 |
| `priority` | integer -100 to 100, default 0 |
| `limit` | integer 1 to 100 |
| `lease_seconds` | integer 1 to 3600 |

Breaking any of these: **400** `invalid_request`.

### Errors

Every error response has this body, with a status and code from the table below:

```json
{ "error": { "code": "not_found", "message": "job 0190f5c2-… not found" } }
```

`code` is the contract; `message` is a non-empty sentence for a human and may change.

| Status | `code` | When |
|---|---|---|
| 400 | `invalid_request` | Malformed JSON, a missing or extra member, a value of the wrong type or out of range, a bad queue name, a bad `Idempotency-Key`. The message says which member or header. |
| 404 | `not_found` | No such job (an `{id}` that is not a UUID also names no job: 404, not 400), or no such route. |
| 405 | `method_not_allowed` | The path exists but not with this method. The response has an `Allow` header listing the methods the path accepts (`GET` implies `HEAD`; listing `HEAD` is optional). |
| 409 | `idempotency_conflict` | An `Idempotency-Key` reused on the same queue with a different body. |
| 409 | `not_cancellable` | Cancelling a job that is not `queued`. |
| 409 | `lease_lost` | A heartbeat, complete or fail from a worker that does not hold a live lease on the job. |
| 413 | `payload_too_large` | Body over 64 KiB. |
| 415 | `unsupported_media_type` | Body not declared as `application/json`. |
| 500 | `internal` | Anything unexpected. The message is fixed text (for example "internal error"): it **never** contains the underlying error's text, which goes to the log instead. |
| 503 | `unavailable` | The database did not answer within the database timeout (`JOBQ_DB_TIMEOUT_MS`), or `/readyz` is not ready. Clients may retry. The message is fixed text, like 500's. |

When a request has several problems, the first in this order is reported: 415, 413, 400, 404, 409. For
example, a `complete` for a job that does not exist with a body missing `worker` is 400; with a valid
body it is 404; for a job that exists but is held by another worker it is 409.

Whether a database failure that is not a timeout (connection refused, say) is 500 or 503 is your choice;
the suite accepts either, with the matching code, as long as nothing leaks.

### Request ids

Every response, errors and `/healthz` included, carries an `X-Request-Id` header. If the request sent an
`X-Request-Id` that follows the rule in the table above, the response echoes it; otherwise the server
generates a fresh one that itself follows the rule (a UUID does). Every log line written while handling
the request carries the same id (see [Logs](#logs)).

### Routing

Any path not listed under [Endpoints](#endpoints) is 404 `not_found`, in the error format above. A listed
path with a method it does not accept is 405 `method_not_allowed` with an `Allow` header.

## Endpoints

All paths below are under the prefix `/v1`, except `/healthz`, `/readyz` and `/metrics`.

### `POST /v1/queues/{queue}/jobs`: enqueue

Body:

| Member | Required | Type |
|---|---|---|
| `payload` | yes | a JSON object (not an array, string, number or `null`) |
| `run_at` | no | an RFC 3339 time with an offset (`Z` or `+02:00`; a time without an offset is 400). Default: now. May be in the past. Returned in UTC, truncated to microseconds. |
| `max_attempts` | no | integer 1 to 20, default 5 |
| `priority` | no | integer -100 to 100, default 0 |

Creates a `queued` job with `attempt` 0. Response: **201** with the job and a `Location: /v1/jobs/{id}`
header.

**Idempotency.** With an `Idempotency-Key` header (rules above; an invalid one is 400; an empty one is
the same as none):

- The first request with a key on a queue creates the job as usual (201) and remembers the key with the
  SHA-256 of the request body's exact bytes.
- A later request with the same key on the same queue and a **byte-for-byte identical body** creates
  nothing and returns **200** with that job **as it is now** (it may have run since).
- The same key on the same queue with a different body (even one differing only in whitespace or key
  order) is **409** `idempotency_conflict`.
- Keys are scoped to the queue: the same key on another queue is unrelated.
- The body is validated before the key is looked at, and a request that fails validation records
  nothing.
- This holds under concurrency: of many simultaneous requests with one key and one body, exactly one
  gets 201 and the rest get 200 with the same job.
- Keys are kept as long as their job (forever, in this version).

### `GET /v1/jobs/{id}`

**200** with the job, or **404** `not_found`.

The stored state is returned as is: a `running` job whose lease has expired still reads as `running`
(with a `lease_expires_at` in the past) until a claim on its queue deals with it (see
[Leases](#leases-retries-and-expiry)).

### `DELETE /v1/jobs/{id}`: cancel

A `queued` job becomes `cancelled`: **200** with the job. A job in any other state (including
`cancelled`): **409** `not_cancellable`. No such job: **404**.

### `POST /v1/queues/{queue}/claim`

Body: `{"worker": string, "limit": 1..100, "lease_seconds": 1..3600}`, all required.

In one transaction, the server:

1. moves to `dead` every job on the queue that is `running` with an expired lease and no attempts left
   (`attempt >= max_attempts`), with `last_error` `"lease expired"`;
2. takes up to `limit` **ready** jobs from the queue, in order of `priority` descending, then `run_at`
   ascending, then `created_at` ascending (then `id`, so the order is total), where ready means:
   - `queued` with `run_at <= now`, or
   - `running` with `lease_expires_at <= now` (an expired lease) and `attempt < max_attempts`;
3. hands each one to `worker`: `state` `running`, `attempt` + 1, `worker` set,
   `lease_expires_at = now + lease_seconds`. A job taken back from an expired lease also gets
   `last_error` `"lease expired"`.

Response: **200** `{"jobs": [...]}`, in the order above. An empty queue gives `{"jobs": []}` (never
`null`).

**Concurrency.** Two concurrent claims never return the same job, and a claim never waits for another
claim's transaction: rows another claim has locked are skipped (Postgres: `FOR UPDATE SKIP LOCKED`).
So when at least `limit × n` jobs are ready, each of `n` simultaneous claims returns exactly `limit` jobs.

### `POST /v1/jobs/{id}/heartbeat`

Body: `{"worker": string, "lease_seconds": 1..3600}`, both required.

If the job is `running`, its `worker` equals `worker`, and its lease has not expired
(`now < lease_expires_at`): sets `lease_expires_at = now + lease_seconds` (from now, not from the old
expiry) and returns **200** with the job. Otherwise **409** `lease_lost`. No such job: **404**.

### `POST /v1/jobs/{id}/complete`

Body: `{"worker": string, "result": any JSON}`. `worker` is required; `result` is optional (absent and
`null` both store `null`).

With a live lease held by `worker` (same test as heartbeat): `state` `succeeded`, `result` stored,
`worker` and `lease_expires_at` cleared to `null`. **200** with the job. Otherwise **409** `lease_lost`.

### `POST /v1/jobs/{id}/fail`

Body: `{"worker": string, "error": string, "retry": boolean}`. `worker` and `error` are required and
non-empty; `retry` is optional, default `true`.

With a live lease held by `worker`: `last_error = error`, `worker` and `lease_expires_at` cleared, and

- if `retry` is true and `attempt < max_attempts`: `state` `queued`,
  `run_at = now + backoff(attempt)`;
- otherwise `state` `dead` (`run_at` unchanged).

**200** with the job. Otherwise **409** `lease_lost`.

`backoff(n) = min(2^(n-1), 300) × base`, where `base` is `JOBQ_BACKOFF_SCALE_MS` milliseconds (default
1000, so 1 s, 2 s, 4 s, … capped at 300 s). `n` is the attempt that just failed, so the first failure
waits one `base`. There is no jitter, so tests are deterministic.

### `GET /v1/queues/{queue}/stats`

**200** `{"queued": n, "running": n, "succeeded": n, "dead": n, "cancelled": n}`: the number of jobs on
the queue in each state, all five members always present (a queue with no jobs gives all zeros). A
`running` job with an expired lease counts as `running`.

### `GET /healthz`

**200** `{"status": "ok"}` while the process is up. It does not touch the database.

### `GET /readyz`

**200** `{"status": "ok"}` when the database answers a trivial query within the database timeout and the
server is not shutting down. Otherwise **503** `unavailable` (error format).

### `GET /metrics`

Milestone 5. See [Metrics](#metrics).

## Leases, retries and expiry

A lease is live while `now < lease_expires_at`. Once it has expired, the worker that held it can no
longer heartbeat, complete or fail the job (409 `lease_lost`), even if no one else has claimed it yet.

Expired leases are dealt with **lazily**, by the next claim on the job's queue (step 1 and 2 of claim):
an expired job with attempts left is handed to the claiming worker with `last_error` "lease expired"; one
with no attempts left becomes `dead` with `last_error` "lease expired". An expired lease counts as a
failed attempt, but without backoff (the job is ready at once).

"now" is the server's clock. A server with Postgres reads it once per operation, in the server or in the
database (`now()` in a transaction); either is fine, as long as a single operation uses one reading.

## The server process

### Configuration

All configuration comes from the environment. An invalid value stops the server at start-up with a
non-zero exit status and a message, on stdout or stderr, that names the variable.

| Variable | Default | Rule |
|---|---|---|
| `DATABASE_URL` | required | A Postgres URL, `postgres://user:password@host:port/db?…` |
| `JOBQ_ADDR` | `127.0.0.1:8080` | `host:port` to listen on |
| `JOBQ_LOG_LEVEL` | `info` | `debug`, `info`, `warn` or `error` (any case) |
| `JOBQ_BACKOFF_SCALE_MS` | `1000` | integer 1 to 60000: the backoff base |
| `JOBQ_SHUTDOWN_TIMEOUT_MS` | `10000` | integer 0 to 3600000: how long a shutdown waits for in-flight requests |
| `JOBQ_DB_TIMEOUT_MS` | `5000` | integer 1 to 60000: the timeout of every database operation, including getting a connection |

The server never prints a secret (the password in `DATABASE_URL`).

### Start-up

The server applies its migrations (idempotently: starting on an up-to-date database changes nothing),
checks that the database answers, then listens. If the database cannot be reached, it exits non-zero
rather than waiting forever.

### Timeouts

Every operation in and out has a timeout: each database operation (`JOBQ_DB_TIMEOUT_MS`), and the HTTP
server's reading of headers and bodies, writing of responses and idle keep-alive connections (your
choice of values; a few seconds for headers, tens of seconds for the rest, is typical). A database
operation that times out is **503** `unavailable`.

### Logs

Logs go to **stdout**, one **JSON object per line**, nothing else on stdout. Each line has a level in a
member named `level` (`debug`, `info`, `warn` or `error`, any case) and a message. Lines written while
handling a request carry the request id in a member named `request_id` (at the top level is best; the
suite also finds it nested, so a span field works). Every request gets an **access log line** with its
`request_id`, method, path, status and a member `duration_ms`: the time to serve it, in milliseconds,
as a JSON number (fractions allowed: `0.42`). That includes a request whose handler fails unexpectedly
(a panic), which is answered 500 `internal` like any other unexpected failure. Every 5xx response is logged at
level `error` with the underlying error's detail, under that request's id.

### Shutdown

On **SIGTERM** or **SIGINT** the server:

1. stops accepting connections (the listening socket is closed, so new connections are refused) and
   reports not-ready on `/readyz` to requests already in flight;
2. lets in-flight requests finish, for up to `JOBQ_SHUTDOWN_TIMEOUT_MS`;
3. then closes whatever is left, closes the database pool and **exits 0**, whether the requests finished
   or the timeout cut them off.

## The worker

`jobq-worker` claims jobs from one queue over the HTTP API and runs them. It never talks to Postgres.

### Configuration

Environment, validated at start-up like the server's (non-zero exit, a message naming the variable):

| Variable | Default | Rule |
|---|---|---|
| `JOBQ_URL` | required | the server's base URL, `http://127.0.0.1:8080` |
| `JOBQ_QUEUE` | required | a valid queue name |
| `JOBQ_WORKER_ID` | `<hostname>-<pid>` | 1 to 128 bytes |
| `JOBQ_CONCURRENCY` | `4` | integer 1 to 100: most jobs running at once |
| `JOBQ_LEASE_SECONDS` | `30` | integer 1 to 3600 |
| `JOBQ_POLL_MS` | `200` | integer 10 to 60000: wait between claims that found nothing |
| `JOBQ_SHUTDOWN_TIMEOUT_MS` | `10000` | integer 0 to 3600000 |
| `JOBQ_LOG_LEVEL` | `info` | as for the server |

### Behaviour

- **Bounded concurrency.** The worker never holds more than `JOBQ_CONCURRENCY` jobs: running jobs plus
  jobs being claimed. It claims with `limit` = the number of free slots.
- **Polling.** When a claim returns fewer jobs than it asked for (or fails), the worker waits
  `JOBQ_POLL_MS` before claiming again; when it returns as many as asked, it claims again as soon as a
  slot is free.
- **Heartbeats.** Each running job is heartbeated every `lease_seconds / 3` with
  `lease_seconds = JOBQ_LEASE_SECONDS`. If a heartbeat answers 409 `lease_lost`, the job's handler is
  cancelled and the worker reports nothing for it. Other heartbeat failures are logged and retried at the
  next tick.
- **Reporting.** A handler's result is sent with `complete`; an error with `fail` (`retry` true, unless
  the error is permanent: see the kinds). If reporting fails, the worker logs it and leaves the job to
  its lease (another worker will get it: at least once).
- **Errors.** The worker survives an unreachable or failing server: it logs and keeps polling.
- **Logs.** Like the server's: JSON lines on stdout.
- **Shutdown.** On **SIGTERM** or **SIGINT** the worker stops claiming and lets running jobs finish (they
  keep heartbeating and are reported as usual), for up to `JOBQ_SHUTDOWN_TIMEOUT_MS`. Then it cancels
  the handlers still running, reports nothing for them (they are left to their leases), and **exits 0**.

### Job kinds

The handler is chosen by `payload.kind`. These built-in kinds exist so the suite can observe the
worker:

| `kind` | Payload | Behaviour |
|---|---|---|
| `echo` | `{"kind": "echo", "value": any}` | Succeeds with `result` = `payload.value` (`null` if absent). |
| `sleep` | `{"kind": "sleep", "ms": integer >= 0}` | Sleeps `ms` milliseconds, honouring cancellation, then succeeds with `result` `{"started_at": time, "finished_at": time}` (RFC 3339 UTC, the worker's clock). |
| `fail` | `{"kind": "fail", "error": string}` | Fails with `error` as the message (retryable). |
| `flaky` | `{"kind": "flaky", "succeed_on": integer >= 1}` | Fails (retryable) while `attempt < succeed_on`; then succeeds with `result` `{"attempt": attempt}`. |
| anything else | | Fails permanently (`retry: false`) with a message that names the kind, e.g. `unknown kind "resize"`. A missing `kind` is also unknown. |

A payload a known kind cannot use (a missing or wrongly typed member, a negative `ms`) fails
permanently with a message that says what is wrong.

## Metrics

`GET /metrics` returns the Prometheus text exposition format (`Content-Type: text/plain; …`) with at
least:

| Metric | Type | Labels | Counts |
|---|---|---|---|
| `jobq_http_requests_total` | counter | `method`, `route`, `status` | every HTTP response |
| `jobq_http_request_duration_seconds` | histogram | `method`, `route` | request durations |
| `jobq_jobs_enqueued_total` | counter | `queue` | jobs created (201; an idempotent replay is not counted) |
| `jobq_jobs_finished_total` | counter | `queue`, `state` | jobs this process moved into `succeeded`, `dead` or `cancelled`, including deaths by lease expiry during a claim |

- `method` is the request method, `status` the response status as a number (`"201"`).
- `route` is the endpoint's path template exactly as written in this document, for example
  `/v1/jobs/{id}` or `/v1/queues/{queue}/jobs`, never the actual path (ids and queue names would make
  one series per job). A request that matches no route has `route="unmatched"`. A 405 has the template
  of the path it matched.
- Counters start when the process starts (they are not persisted).
- The histogram has the usual `_bucket` (with `le`, including `le="+Inf"`), `_sum` and `_count` series.
  Bucket boundaries are your choice.

## Non-goals

These are out of scope on purpose:

- **Authentication and authorisation.** Anyone who can reach the server can use it. Run it on a private
  network.
- **Multi-tenancy.** Queues are names, not tenants: no quotas, no isolation.
- **Exactly-once delivery.** `jobq` is **at least once**. A job may run more than once: a worker can finish
  the work and crash before `complete` reaches the server, or lose its lease while still running (a long
  pause, a partition) after which another worker runs it too. A handler must therefore be
  **idempotent** (running it twice has the same effect as once: use a natural key, an upsert, or a record
  of what was done) or tolerate duplicates. A handler should also stop when it is cancelled, because a
  cancelled handler's job will run again elsewhere.
- **A UI**, **horizontal sharding**, job dependencies, scheduling by cron, and expiry of idempotency
  keys.

## Milestones

| | Milestone | Checked by |
|---|---|---|
| 1 | **Domain and errors.** The state machine, validation, backoff and the error taxonomy as types and pure functions, with no I/O. | the starter's unit tests (`go test`, `cargo test`) |
| 2 | **HTTP.** Every endpoint, validation, error mapping, request ids, body limits, on an in-memory store behind a storage interface. | `conformance/m2_http.py` |
| 3 | **Postgres.** Migrations, the store on a real database, transactions, `SKIP LOCKED` claims, idempotency keys, timeouts on every query. | `conformance/m3_store.py` |
| 4 | **The worker.** Bounded concurrency, heartbeats, cancellation, graceful shutdown of both programs. | `conformance/m4_worker.py` |
| 5 | **Production.** Structured logs, metrics, configuration validation, health and readiness, a small container image, a load test and a profile with a short written finding. | `conformance/m5_production.py` (the image and the profile write-up are yours) |

How to run each check: `conformance/README.md`.
