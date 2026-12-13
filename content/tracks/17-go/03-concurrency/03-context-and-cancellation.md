---
slug: context-and-cancellation
title: "Context and cancellation: code that actually stops"
description: What a context is (an immutable tree whose cancellation flows down), where each convention is written down and its documented exceptions, why every With needs its cancel, deadlines that only shrink, Cause, WithoutCancel and AfterFunc, honouring cancellation in loops, CPU work and blocking calls, errors and values, and what it all costs, measured.
minutes: 50
difficulty: medium
tags: [go, golang, context, cancellation, deadlines, timeouts, net-http, concurrency]
---
A Python service builds reports. The query sometimes fails while a replica catches up, so the service retries with a backoff, and it keeps a five-second budget of its own because no caller ever tells it how long it has:

```python
import time


class ReplicaLagging(Exception):
    pass


class ReportService:
    def __init__(self, query, timeout=5.0):
        self.query = query
        self.timeout = timeout

    def build(self, user_id):
        deadline = time.monotonic() + self.timeout
        for attempt in range(3):
            try:
                return self.query(user_id, timeout=deadline - time.monotonic())
            except ReplicaLagging:
                if attempt == 2:
                    raise
                time.sleep(0.1 * 2**attempt)  # back off: 0.1s, then 0.2s
```

Ported to Go in the first month, the budget becomes a context, and the context goes where the Python kept its budget, on the service:

```go
type ReportService struct {
	ctx   context.Context // set once, in NewReportService
	query func(ctx context.Context, userID string) (Report, error)
}

func NewReportService(query func(context.Context, string) (Report, error)) *ReportService {
	return &ReportService{ctx: context.Background(), query: query}
}

// Build gives the report five seconds, and retries twice with a backoff.
func (s *ReportService) Build(userID string) (Report, error) {
	ctx, cancel := context.WithTimeout(s.ctx, 5*time.Second)
	defer cancel()
	var err error
	for attempt := range 3 {
		var r Report
		if r, err = s.query(ctx, userID); err == nil {
			return r, nil
		}
		time.Sleep(100 * time.Millisecond << attempt) // back off: 100ms, 200ms, 400ms
	}
	return Report{}, err
}
```

It compiles, its tests pass, and the query even takes a context. Behind an HTTP handler, with a client that gives up after 150 ms and a query that takes 300 ms and fails twice before it succeeds, measured on this lesson's machine (Go 1.27.1, a 32-thread Ryzen 9 9950X3D under WSL2):

```text
client: Get "http://127.0.0.1:47311/report?user=42": context deadline exceeded (Client.Timeout exceeded while awaiting headers)
server: Build returned after 1.2s: {42}, <nil>
```

The server went on querying and sleeping for more than a second after anyone could use the answer: three queries and two backoffs in all, every one after the client had gone. Under load, that is how a slow dependency multiplies itself: every abandoned request keeps its share of connections and goroutines busy, and the retries add more. The reviewer's comments: "Where is the caller's context?" (the struct field holds `context.Background()`, so nothing the handler knows reaches `Build`); "Five seconds from when?" (a fresh budget, whatever the caller had left); and "What wakes `time.Sleep`?" (nothing). The fix is small: `Build` takes `ctx context.Context` as its first parameter, derives its timeout from it, and waits out the backoff in a `select`:

```go
// Build gives the report at most five seconds, never more than its caller
// has left, and retries twice with a backoff. It stops when ctx is done.
func (s *ReportService) Build(ctx context.Context, userID string) (Report, error) {
	ctx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	var err error
	for attempt := range 3 {
		var r Report
		if r, err = s.query(ctx, userID); err == nil {
			return r, nil
		}
		select {
		case <-time.After(100 * time.Millisecond << attempt): // back off: 100ms, 200ms, 400ms
		case <-ctx.Done():
			return Report{}, fmt.Errorf("build report for %s: %w", userID, ctx.Err())
		}
	}
	return Report{}, err
}
```

The handler passes `r.Context()`, and the same run ends with the client:

```text
client: Get "http://127.0.0.1:47312/report?user=42": context deadline exceeded (Client.Timeout exceeded while awaiting headers)
server: Build returned after 150ms: {}, build report for 42: context canceled
```

This lesson goes past the context section of [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials): what a context is, where each convention is written down, what Go 1.20 and 1.21 added, and how to write code that stops. Waiting on several channels is from [channels and select](/learn/go/concurrency/channels-and-select).

## What a context is

`context.Context` is an interface of four methods: `Deadline`, `Done` (a channel closed when the work should stop), `Err` (`nil`, then `Canceled` or `DeadlineExceeded` forever after) and `Value`. A context is immutable: `WithCancel`, `WithTimeout`, `WithDeadline` and `WithValue` never change their argument; they return a new child that points to it. The children of a request form a tree, and the package documentation states the one rule that matters: when a context is cancelled, all contexts derived from it are cancelled too. Cancellation flows down the tree, never up, and never sideways.

```go
request, cancelRequest := context.WithCancel(context.Background())
traced := context.WithValue(request, traceKey{}, "4bf92f35")
db, cancelDB := context.WithTimeout(traced, 2*time.Second)
defer cancelDB()
cache, cancelCache := context.WithTimeout(traced, 50*time.Millisecond)
defer cancelCache()
audit := context.WithoutCancel(traced)
```

```mermaid
flowchart TD
    B["Background"] --> R["request: WithCancel"]
    R --> T["traced: WithValue(trace ID)"]
    T --> D["db: WithTimeout 2s"]
    T --> C["cache: WithTimeout 50ms"]
    T -.-> A["audit: WithoutCancel"]
```

The program prints every node's `Err` at three moments:

| Moment | `request` | `traced` | `db` | `cache` | `audit` |
|---|---|---|---|---|---|
| Start | nil | nil | nil | nil | nil |
| After 60 ms: the cache's timeout has fired | nil | nil | nil | `deadline exceeded` | nil |
| The request is cancelled (the client went away) | `canceled` | `canceled` | `canceled` | `deadline exceeded` | nil |

Trace it. The cache's timer fires and cancels the cache node alone: a child's cancellation never reaches its parent or its siblings, so the database call carries on. Then `cancelRequest` runs. The runtime's `cancelCtx` keeps a set of its cancellable children; cancelling one closes its `Done` channel, records its error, cancels each child in turn and clears the set. `traced` is a value node with no channel of its own, so its `Done` is the request's. `db` gets `canceled`; `cache` keeps the error it already had, because the first cancellation wins. `audit` was made by `WithoutCancel` (Go 1.21), which cuts the cancellation link and keeps the values: it still returns the trace ID.

Three mechanisms explain the rest of this lesson. Each cancellable context derived from a cancellable parent is **registered with that parent** until it is cancelled, which is why its cancel function matters. A deadline is **copied down**, and a child's can only be earlier. And `Value` **walks up the chain** one node at a time until it finds the key, which is why a context is not a map.

## The conventions, and where each is written down

| Rule | `context` package docs | Go Code Review Comments, "Contexts" | Google's style decisions, "Contexts" |
|---|---|---|---|
| First parameter, named `ctx` | Yes | "should accept it as their first parameter" | "always the first parameter" |
| Never stored in a struct | Yes, linking the blog post below | Yes, with one exception | Yes, with the same exception |
| Never `nil` | "Pass context.TODO if you are unsure" | | |
| `Background` only at the top | "typically used by the main function, initialization, and tests" | "only use context.Background() directly if you have a good reason" | Entry points only (`main`, `init`); tests use `t.Context()` |
| No custom context types | | "Don't create custom Context types" | "Custom contexts": never |
| Values only for request-scoped data | Yes | Only if it "truly belongs there" | |

`context.TODO` and `context.Background` return the same empty context; the difference is a signal to readers and tools. `TODO` says "this function should take a context and does not yet"; the docs describe it for when the surrounding function "has not yet been extended to accept a Context parameter". `Background` says "this is the root, on purpose". A `Background` in the middle of a call chain is the opening's bug, and Google's decisions call it very rare, preferring a context from the caller "unless it's the wrong context".

The exceptions are written down too. Go Code Review Comments allows a context outside the first parameter for methods whose signature must match an interface in the standard library or a third-party library. Google's decisions list HTTP handlers (the context comes from `req.Context()`), streaming RPC methods (from the stream) and tests (`t.Context()`, Go 1.24). The Go blog post ["Contexts and structs"](https://go.dev/blog/context-and-structs) (Jean Barkhuysen and Matt T. Proud, 2021) explains the one struct that does hold a context, `http.Request`: adding a parameter to `Client.Do` would have broken the Go 1 compatibility promise, so `NewRequestWithContext` stores it on the request instead. The post calls this an exception for backwards compatibility and says that adding a second function that takes a context (`CallContext` beside `Call`) is preferred when it is possible.

The reason behind all of it is the tree. A context in a struct field belongs to whoever built the struct, usually at start-up, and has nothing to do with the request in progress: cancellation cannot reach the call, and the deadline is someone else's. A context as the first parameter belongs to the call, and every reader can see which tree the work hangs from.

## Every `With` has a `cancel`, and it must run

The package documentation says that calling a `CancelFunc` cancels the child and its children, removes the parent's reference to the child, and stops any timer, and that failing to call it "leaks the child and its children until the parent is canceled". The leak is the registration from the previous section. A server's base context lives as long as the process, so a child derived from it and never cancelled lives as long too. Measured with 100,000 children of a long-lived parent, created, used and dropped:

```text
WithCancel, cancel called:                0.0 MiB still reachable
WithCancel, cancel never called:         11.0 MiB still reachable
WithTimeout(1h), cancel called:           0.0 MiB still reachable
WithTimeout(1h), cancel never called:    29.6 MiB still reachable
```

About 115 bytes per forgotten `WithCancel` and 310 per forgotten `WithTimeout`, which also holds its timer until it fires. At 1,000 requests a second that is a slow, steady climb of memory with no goroutine to blame in a profile. `go vet` runs the `lostcancel` check by default and catches both shapes, a cancel thrown away and a cancel some path skips:

```go
func fetchDiscarded(ctx context.Context, key string) (string, error) {
	ctx, _ = context.WithTimeout(ctx, time.Second)
	return lookup(ctx, key)
}

func fetchSkipped(ctx context.Context, key string) (string, error) {
	ctx, cancel := context.WithTimeout(ctx, time.Second)
	if key == "" {
		return "", errors.New("empty key") // returns without calling cancel
	}
	v, err := lookup(ctx, key)
	cancel()
	return v, err
}
```

```text
$ go vet .
lostcancel.go:14:7: the cancel function returned by context.WithTimeout should be called, not discarded, to avoid a context leak
lostcancel.go:19:2: the cancel function is not used on all paths (possible context leak)
lostcancel.go:21:3: this return statement may be reached without using the cancel var defined on line 19
```

The idiom is `defer cancel()` on the line after the `With`, every time, even when the timeout will certainly fire first. The check is easy to defeat: `_ = cancel` silences it, and so does a `CancelFunc` that comes back from a helper rather than straight from a `With`. Keep the call next to the `With`.

## Deadlines only shrink

`WithDeadline`'s documentation: the child's deadline is "adjusted to be no later than d", and if the parent's deadline is already earlier, the call "is semantically equivalent to parent". `WithTimeout(ctx, d)` is `WithDeadline(ctx, now+d)`. So a callee can tighten its caller's budget and can never extend it. A request with one second, 300 ms of authentication, and a search that asks for two seconds and retries with 400 ms per attempt:

```text
handler has 1s
search asked for 2s, has 700ms
  attempt 1 asked for 400ms, has 400ms
  attempt 1: context deadline exceeded
  attempt 2 asked for 400ms, has 300ms
handler gets: search, attempt 2: context deadline exceeded
```

Do the arithmetic as the runtime does: `search` gets min(2 s, 1 s − 300 ms) = 700 ms; attempt 1 gets min(400, 700) = 400 ms and times out; attempt 2 gets min(400, 300) = 300 ms, and when it fails the whole budget is spent, so `search` stops retrying instead of starting attempt 3 with nothing. That last check is the one retry loops forget: a retry whose context is already done is not a retry. Timeouts as a property of the whole system, `http.Server`'s own timeouts and `TimeoutHandler`, are in [concurrency in production](/learn/go/concurrency/concurrency-in-production).

Two consequences reach design. A timeout longer than the caller's does nothing, so a library that documents "times out after 30 s" really times out at whichever is earlier, its 30 s or its caller's deadline. And the deadline does not cross the network on its own: `net/http` does not send it to the server you call, so every service sets its own budget at the edge.

## Causes, detachment and callbacks: what Go 1.20 and 1.21 added

`ctx.Err()` can only say `context canceled` or `context deadline exceeded`. On a cancellation deep in a fan-out, that tells the person reading the log nothing about why. Go 1.20 added `WithCancelCause`, whose cancel function takes an error, and `context.Cause`, which returns it from the cancelled context or any of its descendants. Go 1.21 added `WithDeadlineCause` and `WithTimeoutCause`, which attach a cause to a deadline:

```go
ctx, cancel := context.WithCancelCause(context.Background())
child, stop := context.WithCancel(ctx) // a context derived further down
defer stop()
cancel(fmt.Errorf("fan-out aborted: %w", errShardDown))
fmt.Println("Err:  ", child.Err())
fmt.Println("Cause:", context.Cause(child))
fmt.Println("errors.Is(Cause, errShardDown):", errors.Is(context.Cause(child), errShardDown))

slow, cancelSlow := context.WithTimeoutCause(context.Background(), 10*time.Millisecond,
	errors.New("inventory lookup exceeded its 10ms budget"))
defer cancelSlow()
<-slow.Done()
fmt.Println("Err:  ", slow.Err())
fmt.Println("Cause:", context.Cause(slow))
```

```text
Err:   context canceled
Cause: fan-out aborted: shard 3 unavailable
errors.Is(Cause, errShardDown): true
Err:   context deadline exceeded
Cause: inventory lookup exceeded its 10ms budget
```

`Err` keeps its two values, so every `errors.Is(err, context.Canceled)` in your callers still works; the cause is extra information for whoever logs. Use a cause where the canceller knows something the cancelled code cannot: the sibling that failed, the budget that ran out. [errgroup and bounded parallelism](/learn/go/concurrency/errgroup-and-bounded-parallelism) shows where `errgroup` records its first error this way.

Go 1.21 also added two tools for the edges of the tree. **`WithoutCancel(ctx)`** keeps the parent's values and drops its cancellation and deadline. It is for work that must outlive the request that started it, such as an audit record written after the response. Here is a handler that returns at once and writes its audit record on a goroutine, with three choices of context:

```go
go func() {
	defer close(done)
	ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 2*time.Second)
	defer cancel()
	writeAudit(ctx, "export")
}()
```

```text
r.Context():
  audit "export" lost, trace "4bf92f35": context canceled
context.Background():
  audit "export" written, trace ""
context.WithoutCancel:
  audit "export" written, trace "4bf92f35"
```

`r.Context()` is cancelled the moment the handler returns, so the write is lost; `Background()` writes it but drops the trace ID, so the audit record cannot be joined to the request; `WithoutCancel` keeps both. It also drops the deadline, so give the detached work a timeout of its own, as above. (Google's decisions still mention an internal package for detachment and a link to the proposal; `WithoutCancel` is that proposal, shipped.)

**`AfterFunc(ctx, f)`** runs `f` on its own goroutine once `ctx` is done, and returns a `stop` function. It connects a context to something that has no context, and the next section needs it.

## Honouring cancellation: code that actually stops

A context cancels nothing by itself. Cancelling closes a channel and sets an error; the code running under the context has to notice. There are three places it does.

**Where it waits, it waits in a `select` with `ctx.Done()`.** The backoff in `Build` is the pattern: a timer and `ctx.Done()` in one `select`, so the wait ends at whichever comes first. Every channel send and receive in a pipeline stage gets the same treatment ([channels and select](/learn/go/concurrency/channels-and-select)).

**Where it computes, it checks `ctx.Err()` between units of work.** CPU work has no channel to wait on, so it asks:

```go
// Checksum hashes every block, checking between blocks whether to stop.
func Checksum(ctx context.Context, blocks [][]byte) (uint32, error) {
	h := crc32.NewIEEE()
	for i, b := range blocks {
		if err := ctx.Err(); err != nil {
			return 0, fmt.Errorf("checksum stopped at block %d of %d: %w", i, len(blocks), err)
		}
		h.Write(b)
	}
	return h.Sum32(), nil
}
```

With 100,000 blocks of 64 KiB and a 20 ms deadline it stopped at block 2,318. The check is an atomic load that costs 1.2 ns, measured below, against microseconds per block here; the source comment on `Err` says the atomic is there because it "can matter in tight loops". Choose the unit so that the time between checks is shorter than the latency you would accept for a cancellation.

**Where it blocks, it passes `ctx` to the call.** The standard library's database, HTTP and network calls each have a form that takes a context, and in server code that form is the only one to use:

```go
err := db.QueryRowContext(ctx, "SELECT name FROM users WHERE id = $1", id).Scan(&p.Name)
if err != nil {
	return Profile{}, fmt.Errorf("load profile %s: %w", id, err)
}
req, err := http.NewRequestWithContext(ctx, http.MethodGet, "https://avatars.internal/"+id, nil)
```

`(*net.Dialer).DialContext` does the same for a raw connection. With `http.NewRequestWithContext`, the `Request.WithContext` documentation says the context controls the request's entire lifetime, including reading the response body.

What does **not** stop: anything that does not take a context. `time.Sleep`, `sync.WaitGroup.Wait`, `sync.Mutex.Lock`, a read on a `net.Conn` with no deadline, a call into a library whose API predates contexts. For a connection, `AfterFunc` closes the gap by setting a deadline in the past when the context is done; this is the `context` package's own example, adapted:

```go
// readFrom reads from conn until data arrives or ctx is done. It follows the
// context package's own AfterFunc example.
func readFrom(ctx context.Context, conn net.Conn, b []byte) (int, error) {
	stopped := make(chan struct{})
	stop := context.AfterFunc(ctx, func() {
		conn.SetReadDeadline(time.Now()) // wakes the blocked Read with a timeout error
		close(stopped)
	})
	n, err := conn.Read(b)
	if !stop() {
		// The AfterFunc ran (or is running): wait for it, clear the deadline
		// so the connection stays usable, and report why the read stopped.
		<-stopped
		conn.SetReadDeadline(time.Time{})
		return n, ctx.Err()
	}
	return n, err
}
```

```text
readFrom returned after 51ms: context deadline exceeded
plain Read: still blocked after 1s
```

`stop()` returns `false` when `f` has already started, and its documentation warns that it does not wait for `f` to finish, hence the `stopped` channel. For everything else, the honest answer is that the goroutine keeps running until the call returns: bound it with the library's own timeout, and make sure nothing waits on it.

## Errors: return `ctx.Err()`, wrapped

Google's style best practices, in the documentation conventions for contexts, say a function's cancellation is implied when it takes a context, and if it can return an error, "conventionally it is `ctx.Err()`". Return that error (or wrap it with `%w`, adding what was being done) rather than inventing `errors.New("cancelled")`, so callers can test it. Once it is wrapped, only `errors.Is` sees it: for `fmt.Errorf("build report: %w", context.Canceled)`, `err == context.Canceled` is false and `errors.Is(err, context.Canceled)` is true ([errors are values](/learn/go/errors-and-types/errors-are-values)). `DeadlineExceeded` also satisfies `net.Error` with `Timeout()` true, so code that checks for network timeouts treats it as one.

The decision that matters is what a handler does with each:

```go
// outcome reports how a handler should log err, given the request's context.
func outcome(reqCtx context.Context, err error) string {
	switch {
	case err == nil:
		return "ok"
	case errors.Is(err, context.Canceled) && reqCtx.Err() != nil:
		return "info: the client went away" // not our failure: no alert
	case errors.Is(err, context.DeadlineExceeded):
		return "warn: out of time: " + err.Error() // a latency problem: count it
	default:
		return "error: " + err.Error() // includes a Canceled nobody asked for
	}
}
```

```text
info: the client went away
warn: out of time: build report: context deadline exceeded
error: build report: context canceled
DeadlineExceeded is a net.Error timeout: true
false true
```

The third line is the subtle one. `Canceled` while the request's own context is still alive means something inside the service cancelled a context it should not have, such as a context used after the `errgroup` that owned it returned. Classifying every `Canceled` as "the client left" hides that bug.

## Values: request-scoped, and keyed by a type you own

The package documentation, on `Value`: use context values "only for request-scoped data that transits processes and API boundaries, not for passing optional parameters to functions." Request-scoped and crossing boundaries means a trace ID, a request ID, an authenticated identity: data that middleware sets, that code three packages down needs, and that every function in between would otherwise have to carry without using. A database handle, a logger configured at start-up or a `verbose` flag are not request-scoped: they are dependencies and options, and they belong in struct fields and parameters, where the compiler checks them and a reader can see them. A value hidden in a context is an untyped, optional parameter of every function on the path.

The keys need care. `WithValue`'s documentation says a key should not be a string or any other built-in type, "to avoid collisions between packages using context", and that packages should define keys as an unexported type and offer typed accessors:

```go
// ctxKey is unexported: no other package can make a key equal to these.
type ctxKey int

const requestIDKey ctxKey = 0

// WithRequestID returns a copy of ctx that carries id.
func WithRequestID(ctx context.Context, id string) context.Context {
	return context.WithValue(ctx, requestIDKey, id)
}

// RequestID returns the request ID ctx carries, if any.
func RequestID(ctx context.Context) (string, bool) {
	id, ok := ctx.Value(requestIDKey).(string)
	return id, ok
}
```

Two keys are equal only if their types are, so `ctx.Value("requestID")` from another package returns `nil` here. staticcheck reports a built-in key type:

```text
$ staticcheck .
string_key.go:10:49: should not use built-in type string as key for value; define your own type to avoid collisions (SA1029)
```

A lookup walks up the tree, so its cost grows with depth: about 3 ns for a key one level up, 42 to 47 ns for one 20 levels up. That is cheap per call and one more reason not to use values for anything read in a loop.

## What contexts cost, and how fast cancellation travels

Measured with `testing.Benchmark`, three runs:

| Operation | Time | Allocations |
|---|---|---|
| `WithCancel` and its `cancel` | 113–130 ns | 2 (96 B) |
| `WithTimeout` and its `cancel` | 366–393 ns | 4 (272 B) |
| `WithValue` | 26–32 ns | 2 (56 B) |
| `ctx.Err()` on a live context | 1.2–1.3 ns | 0 |
| `select` on `ctx.Done()` with `default` | 4.0–4.6 ns | 0 |
| `Value`, key 20 levels up | 42–47 ns | 0 |

Deriving a context per outgoing call costs a fraction of a microsecond: nothing next to the call. Cancellation is fast too: from `cancel()` until every waiting goroutine had woken took a median of 1 µs for one goroutine, 28 to 35 µs for 100, and 3.5 to 3.9 ms for 10,000 (each waiting on its own child of the cancelled root, seven runs each). The cost is waking goroutines, about 0.35 µs each, so a request that fans out to thousands of goroutines takes milliseconds to wind down after its client leaves.

The server side of that is `net/http`. `Request.Context` documents that for incoming requests the context "is canceled when the client's connection closes, the request is canceled (with HTTP/2), or when the ServeHTTP method returns". Measured over 60 disconnects on loopback, a handler parked on `<-r.Context().Done()` woke a median of 0.15 to 0.18 ms after the client gave up, never later than 0.31 ms. `context.Cause` reported only `context canceled`: the server records no cause for a disconnect. The last clause of that documentation, "or when the ServeHTTP method returns", is why the audit write above was lost.

## What the community settled on, and where it still argues

Settled, and written in every source above: `ctx` first, never in a struct, never `nil`, every `CancelFunc` called (and checked by `vet`), values only with unexported keys. The Go blog's ["Go Concurrency Patterns: Context"](https://go.dev/blog/context) (Sameer Ajmani, 2014) records where the first rule came from: at Google, every function on the call path between an incoming and an outgoing request takes a context as its first argument.

Still argued:

- **Loggers in the context.** Some codebases put a request-scoped logger in the context, with fields such as the request ID already attached, so any function can log with them. Others call that a hidden dependency. Since Go 1.21, `log/slog` offers a middle way: `Logger.InfoContext(ctx, …)` passes the context to the `Handler`, whose `Handle` method receives it, so a handler can pull the trace ID out of the context while the logger itself stays an explicit dependency. This course's position: pass the logger as a dependency, keep request-scoped identifiers in the context, and let the logging handler join them.
- **Context everywhere, or only where it is used.** Go Code Review Comments says to "err on the side of passing a Context even if you think you don't need to." The other camp keeps pure functions pure: a function that parses a string does not take a context. This course's position: every function that does I/O, waits, or may call something that does takes a context; a function that only computes on its arguments does not, until it loops long enough to need `ctx.Err()`.

## When to break the rule

- **A struct that is one operation.** `http.Request` holds its context, and a `sql.Tx` keeps using the one passed to `BeginTx` until it is committed or rolled back: each represents a single request or transaction, and the context's lifetime is the struct's. A type that lives longer than one operation never holds one.
- **A goroutine owned by a type.** A type that runs a background loop may keep the `CancelFunc` (not the context) in a field to stop it, as `ManagedStore` does in [goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes). Better still, expose `Run(ctx)`.
- **Roots.** `main`, `init`, and a test's `t.Context()` create the tree. So do server frameworks, once per request.
- **Detached work.** Work that must finish after the request (an audit write, a cache fill shared by several callers) runs on `WithoutCancel` plus its own timeout, never on `Background`, which loses the values.

## How it fails in production

**Memory climbs steadily with traffic, and no goroutine is leaked.** Symptom: heap grows linearly with requests served; an in-use heap profile shows the space under `context.WithDeadlineCause`, `time.newTimer` and `(*cancelCtx).propagateCancel`, called from your handler. Diagnosis: a `With` whose `cancel` is not called on some path, children of a long-lived parent registered forever. Fix: `defer cancel()` next to every `With`, and `go vet` in CI.

**Work continues after the client has gone.** Symptom: during an incident, a dependency's load does not drop when your clients start timing out; it rises, as each abandoned request keeps retrying. Diagnosis: a `context.Background()` (or a context stored in a struct) somewhere between the handler and the outgoing call, or a `time.Sleep` in a retry loop, as in the opening. Fix: thread `r.Context()` to every call, wait with `select`, and stop retrying when `ctx.Err()` is set.

**Background work silently lost.** Symptom: a small fraction of audit records, webhooks or cache writes never happen, more of them under load. Diagnosis: a goroutine started in a handler with `r.Context()`, which is cancelled when the handler returns. Fix: `WithoutCancel` with a timeout of its own, and an owner that waits for the goroutine at shutdown.

**Alerts full of `context canceled`.** Symptom: error rates spike whenever clients are impatient (a mobile app backgrounded, a load balancer retrying), and the on-call engineer learns to ignore the alert. Diagnosis: every error logged at the same level. Fix: classify as `outcome` does, report client cancellations as information, deadlines as a latency metric, and keep a `Canceled` with a live request context as a real error.

## What a reviewer flags

- **A `context.Context` field in a struct.** Fix: a `ctx` parameter on each method that needs it.
- **`context.Background()` or `TODO()` below `main` and the handler.** Fix: take the caller's context; `WithoutCancel` when the work must outlive it.
- **A `With` without `defer cancel()` on the next line.** Fix: add it; `vet`'s `lostcancel` finds the rest.
- **`time.Sleep` in code that has a context.** Fix: a `select` on a timer and `ctx.Done()`.
- **A loop of CPU work with no `ctx.Err()` check.** Fix: check between units of work.
- **A blocking call that has a `Context` form, used without it.** Fix: `QueryContext`, `NewRequestWithContext`, `DialContext`.
- **`errors.New("cancelled")`, or `err == context.Canceled`.** Fix: return `ctx.Err()` wrapped with `%w`; compare with `errors.Is`.
- **A string context key, or a dependency carried as a value.** Fix: an unexported key type with accessors; dependencies as fields or parameters.
- **`context canceled` logged as an error.** Fix: classify by `errors.Is` and the request context's state.

## Exercises

The first exercise runs its tests in `testing/synctest` bubbles: time is simulated, so a one-second timeout costs nothing and the test can tell exactly when your code noticed a cancellation. The second is checked by staticcheck.

```exercise
id: retry-honours-caller
title: "Fix it: a retry helper that ignores its caller"
prompt: |
  `Retry.Do` runs an operation up to `Attempts` times, gives each attempt
  its own timeout, and backs off between failures. It takes a context
  because the style guide says so, and then ignores it: every attempt runs
  on a fresh context from `context.Background()`, and the backoff is a
  `time.Sleep`. When the caller gives up (the client disconnected, or the
  request's deadline passed), `Do` keeps calling the downstream service
  for up to `Attempts × PerAttempt` plus the backoffs.

  Fix `Do` so that the caller's context governs everything it does:

  - each attempt's context is derived from the caller's, so cancelling
    the caller cancels the attempt in flight, and a `PerAttempt` longer
    than the caller has left cannot extend the caller's deadline;
  - a cancellation during a backoff ends the wait at once;
  - when the caller's context is done (before the first attempt, during
    one, or between two), `Do` makes no further attempts and returns an
    error that wraps the context's error, so that
    `errors.Is(err, context.Canceled)` works.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"fmt"
    	"time"
    )

    // Retry calls an operation until it succeeds, at most Attempts times. Each
    // attempt may take at most PerAttempt. After a failed attempt it waits
    // Backoff, doubling the wait after every failure.
    type Retry struct {
    	Attempts   int
    	Backoff    time.Duration
    	PerAttempt time.Duration
    }

    // Do runs op under the retry policy and returns nil once an attempt
    // succeeds, or the last attempt's error, wrapped.
    func (r Retry) Do(ctx context.Context, op func(context.Context) error) error {
    	backoff := r.Backoff
    	var err error
    	for attempt := 1; attempt <= r.Attempts; attempt++ {
    		actx, cancel := context.WithTimeout(context.Background(), r.PerAttempt)
    		err = op(actx)
    		cancel()
    		if err == nil {
    			return nil
    		}
    		if attempt < r.Attempts {
    			time.Sleep(backoff)
    			backoff *= 2
    		}
    	}
    	return fmt.Errorf("gave up after %d attempts: %w", r.Attempts, err)
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    	"runtime"
    	"testing"
    	"testing/synctest"
    	"time"
    )

    // Each test runs in a synctest bubble: time is simulated, so a one-second
    // timeout costs nothing, and the bubble knows every goroutine the code starts.

    var errUnavailable = errors.New("service unavailable")

    // failing returns an operation that fails fast n times, then succeeds, and
    // counts its calls.
    func failing(n int, calls *int) func(context.Context) error {
    	return func(ctx context.Context) error {
    		*calls++
    		if *calls <= n {
    			return errUnavailable
    		}
    		return nil
    	}
    }

    // hanging returns an operation that never finishes on its own: like a call to
    // a server that does not answer, it returns only when its context is done.
    func hanging(calls *int, sawDone *time.Duration) func(context.Context) error {
    	start := time.Now()
    	return func(ctx context.Context) error {
    		*calls++
    		<-ctx.Done()
    		*sawDone = time.Since(start)
    		return ctx.Err()
    	}
    }

    func TestRetriesUntilAnAttemptSucceeds(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		calls := 0
    		start := time.Now()
    		err := Retry{Attempts: 5, Backoff: 100 * time.Millisecond, PerAttempt: time.Second}.Do(t.Context(), failing(2, &calls))
    		if err != nil {
    			t.Fatalf("Do = %v, want nil after the third attempt succeeds", err)
    		}
    		if calls != 3 {
    			t.Errorf("attempts = %d, want 3", calls)
    		}
    		if took := time.Since(start); took != 300*time.Millisecond {
    			t.Errorf("Do took %v, want 300ms (backoff 100ms, then 200ms)", took)
    		}
    	})
    }

    func TestGivesUpAfterTheLastAttemptKeepingItsError(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		calls := 0
    		err := Retry{Attempts: 3, Backoff: 10 * time.Millisecond, PerAttempt: time.Second}.Do(t.Context(), failing(100, &calls))
    		if !errors.Is(err, errUnavailable) {
    			t.Errorf("Do = %v, want an error that wraps %v", err, errUnavailable)
    		}
    		if calls != 3 {
    			t.Errorf("attempts = %d, want 3", calls)
    		}
    	})
    }

    func TestEachAttemptHasItsOwnTimeout(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		calls := 0
    		var sawDone time.Duration
    		start := time.Now()
    		err := Retry{Attempts: 2, Backoff: 10 * time.Millisecond, PerAttempt: 50 * time.Millisecond}.Do(t.Context(), hanging(&calls, &sawDone))
    		if !errors.Is(err, context.DeadlineExceeded) {
    			t.Errorf("Do = %v, want an error that wraps context.DeadlineExceeded", err)
    		}
    		if calls != 2 {
    			t.Errorf("attempts = %d, want 2", calls)
    		}
    		if took := time.Since(start); took != 110*time.Millisecond {
    			t.Errorf("Do took %v, want 110ms (50ms, a 10ms backoff, 50ms)", took)
    		}
    	})
    }

    func TestAnAttemptStopsWhenTheCallerCancels(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		ctx, cancel := context.WithCancel(t.Context())
    		time.AfterFunc(30*time.Millisecond, cancel) // the caller gives up while the first attempt runs
    		calls := 0
    		var sawDone time.Duration
    		start := time.Now()
    		err := Retry{Attempts: 3, Backoff: 10 * time.Millisecond, PerAttempt: time.Second}.Do(ctx, hanging(&calls, &sawDone))
    		if sawDone != 30*time.Millisecond {
    			t.Errorf("the attempt's context was done after %v, want 30ms, when the caller cancelled (is the attempt's context derived from the caller's?)", sawDone)
    		}
    		if took := time.Since(start); took != 30*time.Millisecond {
    			t.Errorf("Do took %v, want 30ms: once the caller has cancelled, there is nothing to retry for", took)
    		}
    		if !errors.Is(err, context.Canceled) {
    			t.Errorf("Do = %v, want an error that wraps context.Canceled", err)
    		}
    		if calls != 1 {
    			t.Errorf("attempts = %d, want 1", calls)
    		}
    	})
    }

    func TestStopsWaitingWhenTheCallerCancelsDuringABackoff(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		ctx, cancel := context.WithCancel(t.Context())
    		time.AfterFunc(150*time.Millisecond, cancel) // during the 200ms wait after the second failure
    		calls := 0
    		start := time.Now()
    		err := Retry{Attempts: 5, Backoff: 100 * time.Millisecond, PerAttempt: time.Second}.Do(ctx, failing(100, &calls))
    		if took := time.Since(start); took != 150*time.Millisecond {
    			t.Errorf("Do took %v, want 150ms: it should stop waiting the moment the caller cancels", took)
    		}
    		if !errors.Is(err, context.Canceled) {
    			t.Errorf("Do = %v, want an error that wraps context.Canceled", err)
    		}
    		if calls != 2 {
    			t.Errorf("attempts = %d, want 2", calls)
    		}
    		time.Sleep(time.Hour)
    		synctest.Wait()
    		if n := runtime.NumGoroutine() - before; n != 0 {
    			t.Errorf("goroutines left an hour after Do returned: %d, want 0", n)
    		}
    	})
    }

    func TestAnAttemptNeverOutlivesTheCallersDeadline(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		ctx, cancel := context.WithTimeout(t.Context(), 120*time.Millisecond)
    		defer cancel()
    		want, _ := ctx.Deadline()
    		var got time.Time
    		op := func(actx context.Context) error {
    			got, _ = actx.Deadline()
    			return nil
    		}
    		if err := (Retry{Attempts: 3, Backoff: 10 * time.Millisecond, PerAttempt: time.Second}).Do(ctx, op); err != nil {
    			t.Fatalf("Do = %v, want nil", err)
    		}
    		if !got.Equal(want) {
    			t.Errorf("the attempt's deadline is %v after the start, want %v: a 1s attempt timeout cannot extend the caller's 120ms", got.Sub(want.Add(-120*time.Millisecond)), 120*time.Millisecond)
    		}
    	})
    }

    func TestDoesNotStartWhenTheCallerHasAlreadyCancelled(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		ctx, cancel := context.WithCancel(t.Context())
    		cancel()
    		calls := 0
    		err := Retry{Attempts: 3, Backoff: 10 * time.Millisecond, PerAttempt: time.Second}.Do(ctx, failing(0, &calls))
    		if !errors.Is(err, context.Canceled) {
    			t.Errorf("Do = %v, want an error that wraps context.Canceled", err)
    		}
    		if calls != 0 {
    			t.Errorf("attempts = %d, want 0: the caller cancelled before Do was called", calls)
    		}
    	})
    }
hints:
  - "Which context is each attempt's timeout derived from? `context.WithTimeout(ctx, r.PerAttempt)` gives the attempt whichever deadline is earlier, the caller's or its own."
  - "`time.Sleep` cannot be interrupted. Wait in a `select` with two cases: a timer for the backoff, and `ctx.Done()`."
  - "Check `ctx.Err()` at the top of each attempt, and wrap it with `%w` when you return it."
```

```exercise
id: typed-context-keys
title: "Make it idiomatic: context keys no other package can collide with"
prompt: |
  This package puts a request ID and a tenant name into a request's
  context, and gives callers accessors to read them back. Every test
  passes. The keys are the strings `"requestID"` and `"tenant"`, so any
  other package that stores a value under the same string (a tracing
  middleware, a logging library) silently overwrites or reads this
  package's value. staticcheck reports it as SA1029, and the `context`
  documentation says why: keys should not be of type string or any other
  built-in type, and packages should define keys as an unexported type.

  Give the package its own unexported key type and use values of it as
  the keys. Keep the accessors exactly as they are: callers never see the
  keys. A string hidden in an `any` variable is still a string key, and so
  is a key of an exported type that any package can construct: the checks
  reject both.

  Done when the tests still pass and staticcheck is quiet.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"fmt"
    )

    // WithRequestID returns a copy of ctx that carries the request ID id.
    func WithRequestID(ctx context.Context, id string) context.Context {
    	return context.WithValue(ctx, "requestID", id)
    }

    // RequestID returns the request ID that ctx carries, if any.
    func RequestID(ctx context.Context) (string, bool) {
    	id, ok := ctx.Value("requestID").(string)
    	return id, ok
    }

    // WithTenant returns a copy of ctx that carries the tenant name.
    func WithTenant(ctx context.Context, tenant string) context.Context {
    	return context.WithValue(ctx, "tenant", tenant)
    }

    // Tenant returns the tenant that ctx carries, if any.
    func Tenant(ctx context.Context) (string, bool) {
    	t, ok := ctx.Value("tenant").(string)
    	return t, ok
    }

    // LogPrefix returns the prefix for log lines written on behalf of ctx's
    // request: "[req=<id> tenant=<tenant>] ", leaving out what ctx does not carry.
    func LogPrefix(ctx context.Context) string {
    	id, hasID := RequestID(ctx)
    	tenant, hasTenant := Tenant(ctx)
    	switch {
    	case hasID && hasTenant:
    		return fmt.Sprintf("[req=%s tenant=%s] ", id, tenant)
    	case hasID:
    		return fmt.Sprintf("[req=%s] ", id)
    	case hasTenant:
    		return fmt.Sprintf("[tenant=%s] ", tenant)
    	}
    	return ""
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"testing"
    )

    func TestRequestIDRoundTrips(t *testing.T) {
    	ctx := WithRequestID(context.Background(), "r-7f3a")
    	if got, ok := RequestID(ctx); got != "r-7f3a" || !ok {
    		t.Errorf("RequestID = %q, %v; want %q, true", got, ok, "r-7f3a")
    	}
    }

    func TestTenantRoundTrips(t *testing.T) {
    	ctx := WithTenant(context.Background(), "acme")
    	if got, ok := Tenant(ctx); got != "acme" || !ok {
    		t.Errorf("Tenant = %q, %v; want %q, true", got, ok, "acme")
    	}
    }

    func TestMissingValuesAreReportedAsMissing(t *testing.T) {
    	ctx := context.Background()
    	if got, ok := RequestID(ctx); got != "" || ok {
    		t.Errorf("RequestID(empty context) = %q, %v; want \"\", false", got, ok)
    	}
    	if got, ok := Tenant(ctx); got != "" || ok {
    		t.Errorf("Tenant(empty context) = %q, %v; want \"\", false", got, ok)
    	}
    }

    func TestTheTwoValuesDoNotOverwriteEachOther(t *testing.T) {
    	ctx := WithTenant(WithRequestID(context.Background(), "r-1"), "acme")
    	if got, _ := RequestID(ctx); got != "r-1" {
    		t.Errorf("RequestID = %q after adding a tenant, want %q", got, "r-1")
    	}
    	if got, _ := Tenant(ctx); got != "acme" {
    		t.Errorf("Tenant = %q, want %q", got, "acme")
    	}
    }

    func TestDerivedContextsKeepTheValues(t *testing.T) {
    	ctx := WithRequestID(context.Background(), "r-1")
    	child, cancel := context.WithCancel(ctx)
    	defer cancel()
    	if got, ok := RequestID(child); got != "r-1" || !ok {
    		t.Errorf("RequestID(derived) = %q, %v; want %q, true", got, ok, "r-1")
    	}
    }

    func TestAChildCanReplaceAValueWithoutChangingTheParent(t *testing.T) {
    	parent := WithRequestID(context.Background(), "r-1")
    	child := WithRequestID(parent, "r-2")
    	if got, _ := RequestID(child); got != "r-2" {
    		t.Errorf("RequestID(child) = %q, want %q", got, "r-2")
    	}
    	if got, _ := RequestID(parent); got != "r-1" {
    		t.Errorf("RequestID(parent) = %q after deriving a child, want %q", got, "r-1")
    	}
    }

    func TestLogPrefix(t *testing.T) {
    	bg := context.Background()
    	for _, tc := range []struct {
    		name string
    		ctx  context.Context
    		want string
    	}{
    		{"both", WithTenant(WithRequestID(bg, "r-1"), "acme"), "[req=r-1 tenant=acme] "},
    		{"request ID only", WithRequestID(bg, "r-1"), "[req=r-1] "},
    		{"tenant only", WithTenant(bg, "acme"), "[tenant=acme] "},
    		{"neither", bg, ""},
    	} {
    		if got := LogPrefix(tc.ctx); got != tc.want {
    			t.Errorf("LogPrefix(%s) = %q, want %q", tc.name, got, tc.want)
    		}
    	}
    }
forbid:
  - pattern: '\bany\s*(=\s*"|\(\s*")|interface\s*\{\s*\}\s*(=\s*"|\(\s*")'
    message: "A string stored in an `any` is still a string key: another package can build an equal one. Define an unexported key type."
  - pattern: '(?m)\btype\s+[A-Z][A-Za-z0-9_]*\s+(int|string|struct\s*\{\s*\})\s*$'
    message: "Keep the key type unexported, so no other package can construct one of its values; callers use the accessors instead."
hints:
  - "Two keys of different types are never equal, even if their underlying values are. A type only this package can name gives keys only this package can make."
  - "`type ctxKey int` with two constants, or two empty struct types, are both common. The `context` documentation's own example uses `type key int`."
```

## Senior signals

- You can draw a request's context tree and say which nodes a given cancellation reaches: down from where it happens, never up or sideways, and not through `WithoutCancel`.
- You cite where each convention is written (the package docs, Go Code Review Comments, Google's decisions, the "Contexts and structs" post) and know its documented exceptions.
- You put `defer cancel()` after every `With` and can say what leaks without it: the child's registration with its parent, and its timer.
- You do budget arithmetic: a callee's deadline is the minimum of its own and its caller's, and a retry loop stops when the budget is spent.
- You know what Go 1.20 and 1.21 added (`Cause`, `WithCancelCause`, `WithTimeoutCause`, `WithoutCancel`, `AfterFunc`) and reach for each where it fits.
- You make code stop in all three places: `select` where it waits, `ctx.Err()` where it computes, the context form of every blocking call; and you know which calls cannot be stopped.
- You log `context canceled` from a departed client as information, not as an error, and treat a `Canceled` with a live request context as a bug.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```go
    parent, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
    defer cancel()
    child, cancelChild := context.WithTimeout(parent, time.Hour)
    defer cancelChild()
    d, _ := child.Deadline()
    fmt.Println(time.Until(d) < time.Second)
    ```
  options: ["`true`: the child keeps the parent's earlier deadline", "`false`: a child's deadline replaces its parent's", "It panics, because the child outlives its parent", "`false`: the child asked for an hour and was given it"]
  answer: 0
  explanation: >-
    WithDeadline, and so WithTimeout, adjusts the child's deadline to be no later than the one asked for, and when the parent's is earlier the result is equivalent to the parent: the child has about 100 ms. A callee can shorten its caller's budget but never extend it. Asking for longer than the caller has is not an error; it simply has no effect.
- q: |-
    What does this print?

    ```go
    ctx, cancel := context.WithCancelCause(context.Background())
    cancel(errors.New("shard 3 down"))
    fmt.Println(ctx.Err(), "|", context.Cause(ctx))
    ```
  options: ["`context canceled | context canceled`", "`context canceled | shard 3 down`", "`shard 3 down | shard 3 down`", "`shard 3 down | context canceled`"]
  answer: 1
  explanation: >-
    Err keeps its two documented values, Canceled or DeadlineExceeded, so existing errors.Is checks keep working; the error passed to the cancel function is recorded as the cause and returned by context.Cause, from this context and from any context derived from it. Without a cause, Cause returns the same value as Err.
- q: |-
    What does this print?

    ```go
    type key string

    func main() {
    	ctx := context.WithValue(context.Background(), key("user"), "alice")
    	fmt.Println(ctx.Value("user"), ctx.Value(key("user")))
    }
    ```
  options: ["It does not compile: the key types differ", "`alice <nil>`", "`alice alice`", "`<nil> alice`"]
  answer: 3
  explanation: >-
    Value compares keys with ==, and two interface values are equal only if their dynamic types are equal too: the untyped string "user" is a string, not a key, so the first lookup finds nothing. That is exactly why packages define their own key types: no other package can produce an equal key by accident. Value takes any, so both calls compile.
- q: |-
    `SendReceipt` honours its context and takes about 200 ms. Which change does a reviewer ask for in this handler?

    ```go
    func (s *Store) handleCheckout(w http.ResponseWriter, r *http.Request) {
    	order, err := s.Place(r.Context(), r)
    	if err != nil {
    		http.Error(w, "checkout failed", http.StatusInternalServerError)
    		return
    	}
    	go s.SendReceipt(r.Context(), order) // takes about 200ms
    	w.WriteHeader(http.StatusCreated)
    }
    ```
  options: ["Run it on `context.WithoutCancel(r.Context())` with its own timeout", "Store `r.Context()` on the `Store` so the goroutine can reach it", "Call `SendReceipt` without `go`, so the context stays alive", "Run it on `context.Background()`, which is never cancelled"]
  answer: 0
  explanation: >-
    The request's context is cancelled when the handler returns, which happens at once, so the receipt is almost always lost. WithoutCancel keeps the request's values, such as a trace ID, and drops its cancellation; since it also drops the deadline, the goroutine needs a timeout of its own. Background loses the values. Making the call synchronous works but adds 200 ms to every checkout, and a context in a struct is the habit this lesson removes.
- q: |-
    Each `handle` call is about 50 ms of CPU and no I/O. A request's context is cancelled after one second of a 1,000-job call. What does a reviewer ask for?

    ```go
    func process(ctx context.Context, jobs []Job) error {
    	for _, j := range jobs {
    		if err := handle(j); err != nil { // about 50ms of CPU, no I/O
    			return err
    		}
    	}
    	return nil
    }
    ```
  options: ["Run each job in its own goroutine so cancelling can stop it", "Nothing: a cancelled context stops the goroutine running process", "Check `ctx.Err()` before each job and return it, wrapped", "Add a `select` on `ctx.Done()` with `default` after the loop"]
  answer: 2
  explanation: >-
    Cancellation is cooperative: the context closes a channel and sets an error, and code that never looks at either runs to the end, here about 49 more seconds of CPU for a caller that has gone. CPU work has no channel to wait on, so it checks ctx.Err() between units; the check is an atomic load of about a nanosecond. A goroutine cannot be stopped from outside, and a check after the loop comes too late.
```
