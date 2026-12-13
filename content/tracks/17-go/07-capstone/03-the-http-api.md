---
slug: the-http-api
title: "Milestone 2: the HTTP API on an in-memory store"
description: The second milestone of the Go capstone, every endpoint on net/http and an in-memory store behind an interface, with the decisions it forces (routing, strict decoding, one error mapping, request ids, where the store interface lives), an order of work, the suite's order-of-checks test read back to the specification, four traps reproduced for real, and a review against the reference and its Rust sibling.
minutes: 25
difficulty: hard
tags: [go, golang, capstone, net-http, json, encoding-json-v2, error-handling, middleware, httptest]
---
Milestone 2 puts the whole contract on the wire. Every endpoint of the specification, the error format, request ids and the body limit, served by `net/http`, over a store that keeps jobs in a map behind a mutex. Postgres waits for milestone 3 on purpose: with the store in memory, the suite runs in under three seconds, a failure is always the HTTP layer's or the domain's, and the store contract you get right here is the one Postgres must then keep.

You write four things. `internal/memstore`: the `Store`, one mutex around a map, applying package `job`'s rules. `internal/api`: the routes, the handlers, `readJSON`, `writeError` and the request-id half of `observe`. And `cmd/jobq/main.go`: serve `api.New(memstore.New(…), logger)` on `JOBQ_ADDR` with an `http.Server`, ignoring `DATABASE_URL` for now. The check is the suite, against the server you started:

```bash
make run                  # terminal 1
make conformance M=m2     # terminal 2: 52 tests
```

Your own handler tests come with it, and are faster: the reference's 37 API test cases ran in 0.05 s, the suite's 52 tests in 2.7 s. Expect eight to twelve hours, as an estimate; most of it goes into the edges of decoding and the order of checks. `go test ./...` goes green with this milestone, but one green line checks nothing yet: `internal/memstore`'s test calls the store contract you write in milestone 3, which is still a stub, and `go test -v ./internal/memstore/` says so:

```text
=== RUN   TestStore
    storetest.go:22: TODO(milestone 3): the store contract is not written yet
--- SKIP: TestStore (0.00s)
PASS
```

## The decisions this milestone forces

### Who answers an unknown path or a wrong method?

Go 1.22's `ServeMux` patterns do most of the routing: `"POST /v1/queues/{queue}/jobs"`, `"GET /v1/jobs/{id}"`, `r.PathValue("id")`, the most specific pattern winning whatever the registration order ([net/http done right](/learn/go/services-in-go/net-http-done-right), "Routing with Go 1.22 patterns"). The same lesson lists what the mux still does not do, and one gap is exactly this API's problem: the mux writes its own 404 and 405 bodies, in plain text. Register only the endpoints and a wrong method gets a correct status and the wrong body:

```text
$ curl -s -i -X PUT http://127.0.0.1:18507/v1/jobs/0190f5c2-0000-7000-8000-000000000001
HTTP/1.1 405 Method Not Allowed
Allow: DELETE, GET, HEAD
Content-Type: text/plain; charset=utf-8
X-Content-Type-Options: nosniff
X-Request-Id: 3bcc1ff3-e332-43be-9e62-f5892b7f4685
Content-Length: 19

Method Not Allowed
```

The suite fails twelve subtests on that, each with "an error must have Content-Type application/json". The options are a router that lets you set those handlers (chi), wrapping the mux and rewriting its responses, or registering, for each path, a method-less pattern that is less specific than the real ones and so catches only what they miss, plus `"/"` for everything else. The last keeps the standard library and makes the `Allow` header your job.

### How strict is decoding, and in what order?

The specification wants a single JSON object, no unknown members, no member named twice, names matched case-sensitively, integers that are integers, at most 64 KiB, and `Content-Type: application/json`. [JSON and APIs](/learn/go/services-in-go/json-and-apis) gives the course's position for Go 1.27: decode requests with `encoding/json/v2` (its section "`encoding/json/v2` in Go 1.27" tabulates the differences), because its defaults close the case, duplicate and trailing-data holes that v1 leaves open, and add `RejectUnknownMembers(true)` for typos.

Order is the other half. When a request has several problems, the specification reports the first in the order 415, 413, 400, 404, 409, so the media type is checked before the body is read, the size while it is read (`http.MaxBytesReader`, whose `*http.MaxBytesError` becomes 413), the JSON and the values after that, and only then does the handler ask the store, which is where 404 and 409 come from. One more constraint shapes `readJSON`: an idempotent enqueue fingerprints the body's exact bytes, so the body is read whole (it is small) rather than streamed into the decoder. Optional members decode into pointers, so that absent and `null` (the same thing, by the specification) differ from zero ("Absent, null and zero").

### Where do errors become responses?

Every handler returns an `error`, and one function turns errors into statuses. The starter already declares the shape, `type handlerFunc func(w http.ResponseWriter, r *http.Request) error`, with an `adapt` that calls `writeError` when it gets one: the adapter from net/http done right ("Handlers that return errors"), feeding the single mapping of JSON and APIs ("One place where errors become responses").

`writeError` is where milestone 1's taxonomy pays off. `errors.Is` for the four sentinels, through whatever the store wrapped around them; `errors.AsType` for `*job.ValidationError` (400) and for an `*httpError` type of the API's own, for the failures only HTTP knows about (unknown route, wrong method, wrong media type, too large); `context.DeadlineExceeded` for 503, which milestone 3 needs; and everything else a 500 with fixed text, logged once with the whole chain and the request id. Handling an error once, at the boundary, is [errors are values](/learn/go/errors-and-types/errors-are-values), "Handle an error once".

### Where does the request id come from, and what wraps what?

`observe` wraps the whole mux, so every response carries an `X-Request-Id`, including the mux's 404s and the 413s. It adopts the client's id only if it matches `^[A-Za-z0-9._-]{1,128}$` (anything else could forge or garble log lines), otherwise makes a UUID, sets the response header before calling the next handler, and puts the id in the request's context under an unexported key type. Milestone 5 hangs the access log, the metrics and the recovery of a handler's panic on the same wrapper. The order rule is net/http done right's onion ("Recovery, deadlines, and the order of the onion"): the request id outermost, so that everything inside can read it.

### Why is the store an interface, and why is it declared in `api`?

`api.Store` is declared in the package that uses it, with the methods the handlers call, and neither store imports it to satisfy it. That is the consumer-defined interface of [methods and interfaces](/learn/go/the-go-way/methods-and-interfaces) ("Implicit satisfaction: the consumer declares the interface") and of [structure and dependency injection](/learn/go/services-in-go/structure-and-dependency-injection) ("Interfaces at the seams, defined by the consumer"). It is not small: nine methods, against the proverb that a bigger interface is a weaker abstraction. It earns its size because it is a seam with exactly two real implementations and no partial users. The in-memory store is the fake for every API test ("fakes over mocks", from [testing with dependencies](/learn/go/testing-and-tooling/testing-with-dependencies)), and a test that needs a failing store embeds the interface and overrides only the methods it calls. The interface's doc comment is the store contract: which sentinel each method returns, and that a wrapped `context.DeadlineExceeded` means "did not answer in time".

## Working through it

1. **The store and `main`.** `memstore.New`, every method under the one mutex, applying `job`'s methods, times cut to microseconds as Postgres keeps them. Then `main` with an `http.Server` and a `ReadHeaderTimeout`. Done when `curl -i http://127.0.0.1:8080/healthz` answers.
2. **Routes, `adapt`, `writeError` and the catch-alls.** Run one class of the suite: `cd conformance && JOBQ_URL=http://127.0.0.1:8080 python3 -m unittest -v m2_http.RoutingTest`.
3. **`readJSON`, enqueue and get.** `m2_http.BodyTest`, `m2_http.EnqueueTest`, `m2_http.ValidationTest`. Write the handler tests with them: a table of method, path, body and wanted status and code, run through `srv.ServeHTTP` with `httptest.NewRecorder`, so routing is tested too ([testing with dependencies](/learn/go/testing-and-tooling/testing-with-dependencies), "HTTP: handlers, clients and real transports").
4. **Claim, heartbeat, complete, fail, cancel and stats.** `m2_http.ClaimTest`, `LeaseTest`, `BackoffTest`, `CancelTest`, `StatsTest`. An empty claim answers `{"jobs": []}`, which a nil slice does not give you with v1's encoder.
5. **Idempotency keys** (`m2_http.IdempotencyTest`), then **request ids and health** (`RequestIdTest`, `HealthTest`).
6. **All of it, ten times**, `make lint`, and `go test -race ./internal/job/ ./internal/api/`.

### Reading a failing check

Here is a `complete` handler that passes nearly everything. It decodes the body and hands `worker` to the store without checking it, on the reasoning that an absent worker holds no lease, so the domain will refuse it anyway. The suite's order-of-checks test:

```text
FAIL: test_errors_are_checked_in_the_spec_order (m2_http.ValidationTest.test_errors_are_checked_in_the_spec_order)
----------------------------------------------------------------------
Traceback (most recent call last):
  File "…/conformance/m2_http.py", line 195, in test_errors_are_checked_in_the_spec_order
    self.assertError(self.client.post(unknown, {"result": 1}), 400, "invalid_request", "400 before 404")
…
AssertionError: 400 before 404: POST /v1/jobs/9c36f78c-1996-47bf-a63c-3ec549e73d25/complete answered 404, want 400. Body: {"error":{"code":"not_found","message":"job not found: 9c36f78c-1996-47bf-a63c-3ec549e73d25"}}
```

Read the last line first: the label the test gave this assertion (`400 before 404`), the request, what came back and what was wanted. The traceback's line from `m2_http.py` shows the request in full: a `complete` for a random id, with a body that has `result` and no `worker`. Two things are wrong with that request, and the server reported the later one. The specification's rule, under "Errors":

```text repo:capstones/SPEC.md
When a request has several problems, the first in this order is reported: 415, 413, 400, 404, 409. For
example, a `complete` for a job that does not exist with a body missing `worker` is 400; with a valid
body it is 404; for a job that exists but is held by another worker it is 409.
```

The same shortcut fails two more subtests, for a job that does exist: a `complete` with no `worker`, or a `null` one, answered `409 lease_lost` instead of 400. The fix is not in the store. Every member the body requires is checked, in the handler, before the store is called, because only the handler knows that "absent" is a malformed request rather than a worker without a lease.

## The traps

Each of these was reproduced in a scratch copy of the reference, with its main changed to serve the in-memory store and one deliberate change.

**Decoding with v1.** The strict v1 recipe, `json.NewDecoder` with `DisallowUnknownFields` and a check for trailing data, looks complete. The reference's own handler test catches what it misses, in 50 milliseconds:

```text
--- FAIL: TestRequestErrors (0.00s)
    --- FAIL: TestRequestErrors/duplicate_member (0.00s)
        api_test.go:102: POST /v1/queues/q/jobs = 201 "", want 400 "invalid_request" (body map[attempt:0 … payload:map[] …])
    --- FAIL: TestRequestErrors/member_in_another_case (0.00s)
        api_test.go:102: POST /v1/queues/q/jobs = 201 "", want 400 "invalid_request" (body map[attempt:0 … payload:map[] …])
FAIL
FAIL	example.com/jobq/internal/api	0.052s
```

The suite says the same at the wire, and adds the consequence, since each of those requests created a job:

```text
AssertionError: member named twice: POST /v1/queues/t-x1ds3asb1svn/jobs answered 201, want 400. Body: {"id":"01a26ffa-…","queue":"t-x1ds3asb1svn","state":"queued","payload":{"a":1},…
AssertionError: member in another case: POST /v1/queues/t-x1ds3asb1svn/jobs answered 201, want 400. Body: …
AssertionError: 2 != 0 : a rejected request creates nothing
```

v1 matches `"Payload"` to the `payload` field and lets the last of two `payload` members win, here `{"a": 1}`. A proxy in front that reads the first one sees a different job.

**Comparing with `==`.** Write `case err == job.ErrNotFound:` in `writeError`. `go vet` and staticcheck both stay quiet. Half the 404s survive, because the handler's id parser returns the bare sentinel for a malformed id, while the store wraps it with the id it could not find:

```text
$ curl -s -w ' %{http_code}\n' http://127.0.0.1:18504/v1/jobs/not-a-uuid
{"error":{"code":"not_found","message":"job not found"}}
 404
$ curl -s -w ' %{http_code}\n' http://127.0.0.1:18504/v1/jobs/0190f5c2-0000-7000-8000-000000000001
{"error":{"code":"internal","message":"internal error"}}
 500
```

Four suite tests fail with `answered 500, want 404`, and the log records a 500 at level error for each unknown job. The 500 did not leak anything, which is the boundary doing its job; it was simply the wrong status.

**A read without the lock.** "`Get` only reads, so it needs no lock" is a habit from Python, where the interpreter lock made a dictionary read safe. Go's maps are not safe for a read concurrent with a write. The suite does not see it: its milestone-2 requests come one at a time, and all 52 passed against a copy built with `-race` that logged no race. A handler test that sends enqueues and reads from four goroutines does see it. Run ten times without the race detector, it passed four times and six times killed the test binary:

```text
fatal error: concurrent map read and map write
FAIL	example.com/jobq/internal/api	0.013s
```

With `-race` it failed five runs out of five, naming both lines:

```text
WARNING: DATA RACE
…
      …/internal/memstore/memstore.go:65 +0x5f3
…
      …/internal/memstore/memstore.go:74 +0x8c
--- FAIL: TestParallelRequests (0.11s)
    testing.go:1867: race detected during execution of test
```

A `fatal error` is not a panic: no `recover` catches it, so in production the whole server exits. [Sharing memory safely](/learn/go/concurrency/sharing-memory-safely) covers what the detector finds and what it cannot; the lesson for this store is that every method takes the lock, reads included, and that `make test` runs with `-race` for a reason.

**The request id set too late.** Move `w.Header().Set("X-Request-Id", id)` below the call that runs the next handler. The access log still carries the right id, because the context did; the client gets none, because headers are sent with the first write and changes after that are ignored. Sixteen suite subtests fail, beginning with:

```text
AssertionError: None != 'abc' : a sane X-Request-Id is echoed
AssertionError: unexpectedly None : GET /healthz has no X-Request-Id
```

## Build it first. Then come back.

Stop here and build the milestone. Come back when `make conformance M=m2` passes ten times in a row and `make lint` is clean.

## Reviewing against the reference

**The catch-all patterns.** After registering every endpoint, `routes` registers each path once more without a method, and `"/"`:

```go repo:capstones/go/reference/internal/api/api.go
	// ServeMux answers an unknown path or method in plain text. These
	// patterns are less specific than the ones above, so they catch only
	// what those miss, and answer in the API's error format.
	for path, methods := range allowed {
		if slices.Contains(methods, "GET") {
			methods = append(methods, "HEAD")
		}
		slices.Sort(methods)
		allow := strings.Join(methods, ", ")
		mux.Handle(path, s.adapt(func(w http.ResponseWriter, r *http.Request) error {
			w.Header().Set("Allow", allow)
			return errMethodNotAllowed
		}))
	}
	mux.Handle("/", s.adapt(func(w http.ResponseWriter, r *http.Request) error {
		return errNoRoute
	}))
```

The `allowed` map is built from the same route table as the real patterns, so a new endpoint cannot be missing from `Allow`. Both catch-alls return errors like any handler, so their responses go through `writeError` and get the API's format.

**Strict decoding, in the specification's order.**

```go repo:capstones/go/reference/internal/api/respond.go
func readJSON(w http.ResponseWriter, r *http.Request, dst any) ([]byte, error) {
	if mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type")); err != nil || mt != "application/json" {
		return nil, errUnsupportedType
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, maxBody))
	if _, ok := errors.AsType[*http.MaxBytesError](err); ok {
		return nil, errTooLarge
	}
	if err != nil {
		return nil, badBody("could not be read: %v", err)
	}
	// Decoding null or an empty body into a struct is not an error, so
	// insist on an object first.
	if !bytes.HasPrefix(bytes.TrimLeft(body, " \t\r\n"), []byte("{")) {
		return nil, badBody("must be a JSON object")
	}
	if err := jsonv2.Unmarshal(body, dst, jsonv2.RejectUnknownMembers(true)); err != nil {
		return nil, badBody("%s", strings.TrimPrefix(err.Error(), "json: "))
	}
	return body, nil
}
```

Four details. `mime.ParseMediaType` lowercases the type and drops parameters, which is how `Application/JSON; charset=utf-8` passes and `application/jsonx` does not. `MaxBytesReader` gets the `ResponseWriter` so that it can tell the server to close the connection after an oversized body. A body of `null` decodes into a struct without error, hence the check for `{`. And the decoder's message goes to the client, minus its `json: ` prefix. For `"max_attempts": "5"` that is `body: cannot unmarshal JSON string into Go int within "/max_attempts"`: a JSON Pointer to the member, no Go field name, but a Go type name. A reviewer could fairly ask for messages written by hand, at the price of mapping each kind of v2 error.

**Order inside a handler.**

```go repo:capstones/go/reference/internal/api/handlers.go
func (s *Server) heartbeat(w http.ResponseWriter, r *http.Request) error {
	var req struct {
		Worker       *string `json:"worker"`
		LeaseSeconds *int    `json:"lease_seconds"`
	}
	if _, err := readJSON(w, r, &req); err != nil {
		return err
	}
	worker, err := validWorker(req.Worker)
	if err != nil {
		return err
	}
	lease, err := validLease(req.LeaseSeconds)
	if err != nil {
		return err
	}
	id, err := jobID(r)
	if err != nil {
		return err
	}
	j, err := s.store.Heartbeat(r.Context(), id, worker, lease)
```

The request type is anonymous and local, one per endpoint, with pointers for presence. The body is decoded and validated before the path's id is even parsed, because a malformed id is a 404 and must not win over a bad body. Small helpers (`validWorker`, `validLease`, `valueOr`, a generic default for optional members) keep eight handlers readable without a validation framework.

**One mapping.**

```go repo:capstones/go/reference/internal/api/respond.go
	status, code, message := http.StatusInternalServerError, "internal", "internal error"
	switch {
	case errors.Is(err, job.ErrNotFound):
		status, code, message = http.StatusNotFound, "not_found", err.Error()
	case errors.Is(err, job.ErrNotCancellable):
		status, code, message = http.StatusConflict, "not_cancellable", err.Error()
	case errors.Is(err, job.ErrLeaseLost):
		status, code, message = http.StatusConflict, "lease_lost", err.Error()
	case errors.Is(err, job.ErrIdempotencyConflict):
		status, code, message = http.StatusConflict, "idempotency_conflict", err.Error()
	case errors.Is(err, context.DeadlineExceeded):
		status, code, message = http.StatusServiceUnavailable, "unavailable", "the database did not answer in time; retry later"
```

The default is the 500, so an error nobody anticipated is safe by construction. For the four sentinels, the message sent is `err.Error()`, the wrapped chain: safe only because every layer that wraps them in this module adds client-safe text (a job id). That is a convention, not a guarantee; a store that wrapped `ErrNotFound` with a SQL fragment would leak it. Sending the sentinel's own text would be stricter, at the cost of the id in the message.

**One mutex.** The in-memory store's `update` locks, finds the job, applies the transition in place and returns a copy. One `sync.Mutex` rather than a `RWMutex` is right here: nearly every request writes, so a read-write lock would add machinery and buy nothing.

**A panic is a 500 like any other.** `observe` does not call the next handler directly; it calls `serve`, which recovers:

```go repo:capstones/go/reference/internal/api/observe.go
func (s *Server) serve(next http.Handler, w *statusRecorder, r *http.Request) (aborted bool) {
	defer func() {
		v := recover()
		if v == nil {
			return
		}
		if v == http.ErrAbortHandler {
			panic(v)
		}
		err := fmt.Errorf("handler panicked: %v\n%s", v, debug.Stack())
		if !w.started {
			s.writeError(w, r, err) // logs it, as it logs every 5xx
			return
		}
		s.logger.LogAttrs(r.Context(), slog.LevelError, "request failed",
			slog.Int("status", w.status), slog.String("error", err.Error()))
		aborted = true
	}()
	next.ServeHTTP(w, r)
	return false
}
```

Without it, `net/http` recovers the panic itself, but only to drop the connection and print the stack on its own logger, with no response, no request id and no access-log line. With it, a handler made to panic on a nil map in a scratch copy answered with the API's error, and the log carried the panic under the request's id, followed by the access-log line:

```text
$ curl -s -i -H 'X-Request-Id: req-42' http://127.0.0.1:18505/v1/queues/q/stats
HTTP/1.1 500 Internal Server Error
Content-Type: application/json
X-Request-Id: req-42
Content-Length: 57

{"error":{"code":"internal","message":"internal error"}}
```

```text
{"time":"…","level":"ERROR","msg":"request failed","status":500,"error":"handler panicked: assignment to entry in nil map\ngoroutine 57 [running]:\nruntime/debug.Stack()…","request_id":"req-42"}
{"time":"…","level":"INFO","msg":"request","method":"GET","path":"/v1/queues/q/stats","route":"/v1/queues/{queue}/stats","status":500,"duration_ms":0.271723,"request_id":"req-42"}
```

The two exceptions are deliberate. `http.ErrAbortHandler` is a handler's own request to drop the connection, so it passes through; and once the response has started, a 500 can no longer be sent, so the request is logged and the connection dropped. What stays open is whether to keep serving at all. Recovering assumes the panic left nothing shared half-changed. The store's lock is released by its `defer`, but a transition that panicked halfway through stays half-applied in the map, and later requests see it. A team that would rather restart than serve from state it cannot trust would log and count the panic, then exit the process (re-panicking is not enough: `net/http` would recover that too); the cost is every request in flight on the process, for one bad one.

### The same milestone in Rust

The Rust reference meets the same order of checks with a different mechanism. axum runs a handler's extractors before its body, in argument order, and path extractors before the body extractor, so a job id parsed during extraction would answer 404 before a bad body could answer 400. Its fix is to make the id lazy:

```rust repo:capstones/rust/reference/src/api/extract.rs
/// The `{id}` of a job's path, parsed when the handler asks for it rather
/// than as the request is extracted. The spec reports a bad body (400)
/// before an unknown job (404), and extractors run before the handler reads
/// the body, so the handler decides when to look.
pub(super) struct JobPath(String);
```

In Go, the order is the order of statements in each handler, visible and easy to get wrong eight times; in Rust, it is the order of extractors, enforced once and easy to get wrong in one place. Its bodies are also validated while they decode, because `worker: WorkerId` cannot hold an invalid name. [The Rust track's version of this milestone](/learn/rust/capstone/the-http-api) reviews the rest.

## Self-review checklist

- Every path in the specification answers a wrong method with 405, the error format and an `Allow` header built from the same table as the routes.
- An unknown path, `/` included, is a JSON 404.
- `readJSON` checks media type, then size, then JSON, and every handler validates its body before it parses the id or calls the store.
- Duplicate members, members in another case, unknown members, trailing data, `null` and an empty body are all 400.
- A body of exactly 65,536 bytes is accepted; 65,537 is 413.
- Optional members distinguish absent and `null` from zero; required ones refuse both.
- Errors are matched with `errors.Is` and `errors.AsType`, in one function, and a 5xx sends fixed text and is logged once with the request id.
- `X-Request-Id` is set before the handler writes, on every response, and an insane one is replaced.
- An empty claim answers `{"jobs": []}`.
- Every store method takes the lock, reads included, and `go test -race` is clean.
- The handler tests run through the mux, and at least one runs requests in parallel.

## Senior signals

- You know what `ServeMux` does and does not do since Go 1.22, and keep the standard library by filling its gaps rather than replacing it.
- You put the order of a request's checks in the code's shape, so that 415, 413, 400, 404 and 409 fall out of where each check sits.
- You decode requests strictly by default, and can name what v1 lets through that v2 refuses.
- You map errors to responses in one place, with a safe default, and treat any message built from a wrapped chain as a leak risk.
- You run the race detector on anything with a mutex, because a suite that sends one request at a time cannot see a data race.

## Check yourself

```quiz
- q: >-
    A `complete` handler decodes `{"worker": …, "result": …}` and passes the worker straight to the store, reasoning that an absent worker holds no lease and the domain will refuse it. What does the suite's order-of-checks test report for a `complete` on an unknown job with the body `{"result": 1}`?
  options: ["`answered 409, want 400`: the domain refused the empty worker", "Nothing: an absent worker and an unknown job are both 404", "`answered 400, want 404`: validation ran before the lookup", "`answered 404, want 400`: the store looked up the job first"]
  answer: 3
  explanation: >-
    The store looks the job up before it applies the transition, so for an unknown job it says not found, and the 400 the specification wants first never happens. For a job that exists, the same shortcut answers 409 lease_lost where 400 is wanted. Required members are checked in the handler, before the store is called.
- q: |-
    What does this program print?

    ```go
    	body := []byte(`{"payload": {}, "Payload": {"admin": true}}`)

    	var v1 enqueueRequest
    	dec := json.NewDecoder(bytes.NewReader(body))
    	dec.DisallowUnknownFields()
    	err := dec.Decode(&v1)
    	fmt.Printf("v1: %s %v\n", v1.Payload, err)
    ```
  options: ["`v1: {\"admin\": true} <nil>`", "`v1: {} json: unknown field \"Payload\"`", "`v1: {} <nil>`", "`v1:  json: duplicate field \"payload\"`"]
  answer: 0
  explanation: >-
    v1 matches member names to fields case-insensitively, so Payload is not unknown: it is the payload field again, and the last value wins. DisallowUnknownFields does not help. encoding/json/v2 matches case-sensitively and, with RejectUnknownMembers, refuses the body naming the member "Payload".
- q: |-
    `writeError` is written with `==`, and the store wraps its sentinel as `fmt.Errorf("%w: %s", ErrNotFound, id)`. What does this print?

    ```go
    func status(err error) int {
    	switch {
    	case err == ErrNotFound:
    		return 404
    	default:
    		return 500
    	}
    }

    func main() {
    	fmt.Println(status(parseID("42")), status(get("0190f5c2-0000-7000-8000-000000000001")))
    }
    ```
  options: ["`500 500`: a sentinel never equals itself once returned", "`404 404`: `==` compares the error messages' prefixes", "It does not compile: errors cannot be compared with `==`", "`404 500`: only the unwrapped sentinel compares equal"]
  answer: 3
  explanation: >-
    parseID returns the sentinel itself, so == is true. get returns a new error that wraps it; the wrapper is a different value, so == is false and the request becomes a 500. errors.Is walks the chain and answers 404 for both. Neither go vet nor staticcheck reports the comparison.
- q: |-
    A request-id middleware is written like this. What does a client see on a 404 from the handler inside it?

    ```go
    		next.ServeHTTP(w, r)
    		w.Header().Set("X-Request-Id", id)
    ```
  options: ["A second response with only the header", "The id on errors, but not on 200 responses", "No `X-Request-Id` header at all", "The id, since headers are sent when the handler returns"]
  answer: 2
  explanation: >-
    Headers go out with the first write, here the handler's WriteHeader; changing the header map afterwards does nothing. Measured with httptest, the 404 arrived with an empty X-Request-Id. Set response headers before calling the next handler; the context value, unlike the header, was there in time, so the logs looked right.
- q: |-
    `Get` takes no lock because it only reads. What happens when this runs with one goroutine enqueueing and another reading, without `-race`?

    ```go
    func (s *Store) Get(id string) (Job, bool) {
    	j, ok := s.jobs[id]
    	if !ok {
    		return Job{}, false
    	}
    	return *j, true
    }
    ```
  options: ["It panics, and a recovery middleware turns that into a 500", "It can stop the process with `fatal error: concurrent map read and map write`", "It is safe: map reads are atomic, only concurrent writes race", "It returns stale jobs now and then, but never fails"]
  answer: 1
  explanation: >-
    The runtime detects some concurrent map access and stops the program with a fatal error, which recover cannot catch, so a server would exit. The program here did so on every run, and a handler test of the same mistake crashed six runs out of ten; with -race it was reported every time. Every method of the store takes the lock.
- q: >-
    A teammate moves `Store` out of package `api` into a new package `store`, next to a `store.NewMemory` and a `store.NewPostgres`, "so that everything about storage is in one place". What is the strongest review comment?
  options: ["Approve, but make the stores return `store.Store` rather than concrete types", "Approve, as long as the interface keeps exactly the same nine methods", "The handlers are the consumer; the interface belongs in `api`, and the stores need not import it", "Split it into nine one-method interfaces, since small interfaces are idiomatic"]
  answer: 2
  explanation: >-
    Go interfaces belong to the package that uses them: the stores satisfy api.Store implicitly, return concrete types, and import nothing from the API. Moving the interface beside the implementations is the provider-side habit that Go Code Review Comments warns against. Splitting it would not help, since every handler test needs a whole store, and returning the interface hides the concrete types callers may need.
```
