---
slug: net-http-done-right
title: "net/http done right: handlers, patterns, middleware and a server with limits"
description: The standard library as the production server. http.Handler as the one abstraction, Go 1.22 ServeMux patterns and precedence, middleware that keeps the status code and survives a panic, context keys, error-returning handlers, the server limits that default to none, what one request costs, and when chi is worth a dependency.
minutes: 55
difficulty: medium
tags: [go, golang, net-http, servemux, middleware, http-server, timeouts, chi, services]
---
A Python service starts with a framework. Flask gives you a router, a request object, a development server and a decorator that ties them together:

```python
@app.route("/users/<user_id>", methods=["GET", "DELETE"])
def user(user_id):
    if request.method == "DELETE":
        store.delete(user_id)
        return "", 204
    name = store.get(user_id)
    if name is None:
        abort(404)
    return name

app.run(port=8080)
```

In production nobody runs `app.run`: gunicorn or uvicorn is the real server, and the framework sits behind it. The first Go port keeps the shape and drops what Flask did for free. It compiles, it works on the happy path, and it is the version that appears in many tutorials:

```go
func serve() {
	http.HandleFunc("/users/", userHandler)
	log.Fatal(http.ListenAndServe(":8080", nil))
}

func userHandler(w http.ResponseWriter, r *http.Request) {
	id := strings.TrimPrefix(r.URL.Path, "/users/")
	if r.Method == "GET" {
		name, ok := store.Get(id)
		if !ok {
			http.Error(w, "no user "+id, 404)
			return
		}
		fmt.Fprintf(w, "%s\n", name)
	} else if r.Method == "DELETE" {
		store.Delete(id)
		w.WriteHeader(204)
	}
}
```

The same mux, sent four requests through `httptest` (the whole program is in the lesson's examples; Go 1.27.1 throughout):

```text
GET /users/42              -> 200 "Ada"
PUT /users/42              -> 200 ""
GET /users/42/orders       -> 404 "no user 42/orders"
GET /debug/pprof/cmdline   -> 200 "/tmp/go-build1146460298/b001/exe/habit"
```

Every line is a review comment.

1. **`PUT` gets a 200 with an empty body.** The if-chain has no `else`, a handler that writes nothing sends 200, and the client believes its update succeeded. Flask answered 405 from the `methods=` list.
2. **The prefix match is a parser you wrote by accident.** `42/orders` became an id. Flask's `<user_id>` matched one segment; `TrimPrefix` matches everything.
3. **The server has no limits.** `ListenAndServe` builds an `http.Server` whose timeouts are all zero, which the documentation defines as no timeout.
4. **The process serves pprof to the internet.** `nil` means `http.DefaultServeMux`, a package-level global, and `net/http/pprof`, imported here by a dependency, registers itself on it. `/debug/pprof/cmdline` answered with the process's command line, flags and all.
5. **There is nowhere to put the cross-cutting work.** No request id, no access log, no recovery: the things Flask's extensions and gunicorn's config gave you.

In Go the standard library is the production server: there is no gunicorn underneath. That is why the defaults matter, and why this lesson is about setting them. It assumes [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) and the [context lesson](/learn/go/concurrency/context-and-cancellation), and builds the rest of the module's service on what it sets up: [JSON and APIs](/learn/go/services-in-go/json-and-apis) owns request bodies and error responses, and [structure and dependency injection](/learn/go/services-in-go/structure-and-dependency-injection) owns `main`.

## One interface: `http.Handler`

Everything in `net/http` composes over one method:

```go fragment
type Handler interface {
	ServeHTTP(ResponseWriter, *Request)
}
```

A mux is a `Handler` that picks another `Handler`. Middleware is a function that takes a `Handler` and returns one. `http.TimeoutHandler`, `http.MaxBytesHandler` and `http.StripPrefix` are `Handler` decorators, the server calls one `Handler`, and chi's router is a `Handler` too. `http.HandlerFunc` is the adapter that lets a plain function be one: a function type with a `ServeHTTP` method that calls itself. Effective Go's "Interfaces and methods" section uses this very type as its example of a method on a function type.

The interface's documentation carries two rules that shape everything below. Returning from `ServeHTTP` signals that the request is finished, so nothing may touch the `ResponseWriter` afterwards (a goroutine that writes the response later is a bug). And if `ServeHTTP` panics, the server recovers it, logs a stack trace to its error log and closes the connection. A client of a handler that panics does not get a 500; measured with curl against a server with no recovery middleware:

```text
curl: (52) Empty reply from server
```

Handlers that need dependencies get them through a closure. Mat Ryer's ["How I write HTTP services in Go after 13 years"](https://grafana.com/blog/2024/02/09/how-i-write-http-services-in-go-after-13-years/) (2024) describes the shape many teams use: a function that takes the store, the logger and the configuration and returns the `http.Handler`. Dependencies are explicit in the signature, a test builds the handler with fakes, and there is no framework container. The module's last lesson takes that idea to the whole service.

## Routing with Go 1.22 patterns

Since Go 1.22, `ServeMux` matches methods and path wildcards. The habit's routes, written the way a Go reviewer expects:

```go
// routes is the one place every route of the service is listed.
func routes(store *Store) *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /users/{id}", getUser(store))
	mux.HandleFunc("DELETE /users/{id}", deleteUser(store))
	mux.HandleFunc("GET /users/me", getMe)
	mux.HandleFunc("GET /files/{path...}", getFile)
	mux.HandleFunc("GET /{$}", home)
	return mux
}

func getUser(store *Store) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		id := r.PathValue("id")
		name, ok := store.Get(id)
		if !ok {
			http.Error(w, "no user "+id, http.StatusNotFound)
			return
		}
		fmt.Fprintln(w, name)
	}
}
```

```text
GET /users/42              -> 200 "Ada"
PUT /users/42              -> 405 Allow: DELETE, GET, HEAD "Method Not Allowed"
GET /users/42/orders       -> 404 "404 page not found"
GET /users/me              -> 200 "the signed-in user"
GET /files/docs/a/b.txt    -> 200 "file docs/a/b.txt"
GET /                      -> 200 "home"
GET /nope                  -> 404 "404 page not found"
GET /debug/pprof/cmdline   -> 404 "404 page not found"
```

The pattern syntax, from the `ServeMux` documentation, is `[METHOD ][HOST]/[PATH]`:

- **A method** restricts the pattern to it, except that `GET` also matches `HEAD`. When the path matches some pattern but the method matches none, the mux answers 405 with an `Allow` header listing the methods that would have worked, as the `PUT` line shows.
- **`{name}`** matches exactly one path segment; `r.PathValue("name")` returns it, as a string. Parsing it into an integer or a UUID is still your job.
- **`{name...}`** must come last and matches the rest of the path, slashes included. A trailing slash in a pattern (`/static/`) is an anonymous `...`: it matches the whole subtree.
- **`{$}`** matches only the end of the path. `GET /` alone matches every GET request that nothing more specific claims, which is the classic accident (see the first quiz question); `GET /{$}` matches only `/`.

When several patterns match a request, the most specific one wins. The Go blog's ["Routing Enhancements for Go 1.22"](https://go.dev/blog/routing-enhancements) (Jonathan Amsterdam, 2024) explains why the team chose that rule: it is based on what patterns mean rather than how they look. A pattern is more specific than another if it matches a strict subset of its requests. `/users/me` matches one path, `/users/{id}` matches that path and infinitely many others, so `GET /users/me` wins for `/users/me` whichever order you register them in. Registration order never matters, unlike Flask, Express or a chain of `if`s, where the first match wins and a route added above another silently steals its traffic.

Trace `GET /users/me` through the five patterns:

| Pattern | Method matches? | Path matches? | In the race |
|---|---|---|---|
| `GET /users/{id}` | yes | yes, `id` = `me` | yes |
| `DELETE /users/{id}` | no | yes | no (remembered for a 405's `Allow` if nothing matches) |
| `GET /users/me` | yes | yes | yes, and its requests are a subset of `GET /users/{id}`'s: it wins |
| `GET /files/{path...}` | yes | no | no |
| `GET /{$}` | yes | no | no |

When neither of two overlapping patterns is more specific, the mux refuses at registration. The blog's own example, `GET /posts/{id}` and `/{resource}/latest`, both match `/posts/latest`, and each also matches requests the other does not:

```text
panic: pattern "/{resource}/latest" (registered at /…/routes.go:94) conflicts with pattern "GET /posts/{id}" (registered at /…/routes.go:93):
/{resource}/latest and GET /posts/{id} both match some paths, like "/posts/latest".
But neither is more specific than the other.
/{resource}/latest matches "/resource/latest", but GET /posts/{id} doesn't.
GET /posts/{id} matches "/posts/id", but /{resource}/latest doesn't.
```

A panic at start-up is the right failure: the ambiguity is found by the first test that builds the mux, not by the first customer whose request takes the wrong route. Two more behaviours come from the documentation's "Trailing-slash redirection" and "Request sanitizing" sections: a request for `/images` is redirected to `/images/` when only the subtree is registered, and paths with `.`, `..` or repeated slashes are redirected to their clean form before matching. If you need the old prefix-only behaviour of Go 1.21 and earlier, `GODEBUG=httpmuxgo121=1` restores it; a module whose `go` line is older than 1.22 gets the old behaviour by default, which is the usual explanation for "my `{id}` pattern only matches the literal string `{id}`".

### What the mux still does not do

The 1.22 mux removed the main reason services pulled in gorilla/mux or httprouter. Three gaps remain, and they are the honest reasons to add a router:

- **Groups and per-route middleware.** There is no `Group` or `With`. You wrap handlers yourself: `mux.Handle("POST /admin/users", requireAdmin(createUser(store)))`, or mount a second mux under a prefix with `http.StripPrefix`. With five admin routes that is fine; with fifty, the repetition is where mistakes hide.
- **Constraints.** `{id}` matches any segment. chi lets you write `{id:[0-9]+}` and get a 404 for `/users/abc`; with the standard mux, the handler parses and rejects.
- **Custom 404 and 405 responses.** The mux writes its own plain-text bodies. A JSON API that promises a JSON error body for every response has to wrap the mux and rewrite those, or use a router that lets you set the handlers.

## Middleware is a function from `Handler` to `Handler`

Flask has `before_request` hooks and WSGI middleware; Go has a type signature, `func(http.Handler) http.Handler`. The middleware gets the next handler and returns a new one that does something before calling it, after it, or instead of it. Four of them cover most services. First, a request id carried in the request's context:

```go
// ctxKey is unexported, so no other package can build a key equal to ours.
type ctxKey int

const requestIDKey ctxKey = 0

// RequestIDFrom returns the request id stored by WithRequestID, or "".
func RequestIDFrom(ctx context.Context) string {
	id, _ := ctx.Value(requestIDKey).(string)
	return id
}

// WithRequestID takes the caller's X-Request-Id or makes one, stores it in the
// request's context, and echoes it on the response.
func WithRequestID(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		id := r.Header.Get("X-Request-Id")
		if id == "" || len(id) > 64 {
			id = uuid.New().String()
		}
		w.Header().Set("X-Request-Id", id)
		ctx := context.WithValue(r.Context(), requestIDKey, id)
		next.ServeHTTP(w, r.WithContext(ctx))
	})
}
```

The key's type is the point. The `context.WithValue` documentation says a key should not be a string or any other built-in type, to avoid collisions between packages, and that users should define their own key types. Context lookup compares keys with `==`, interface values included, so a key of the unexported type `ctxKey` can never equal a key from another package, even one that also used the value `0` or the string `"request-id"`. Staticcheck's SA1029 reports a built-in key type. The exported accessor, `RequestIDFrom`, is the only way in, which also keeps the value's type in one place. (`uuid` is a new standard-library package in Go 1.27; on older releases, `crypto/rand.Text` from Go 1.24 makes a good id.) Context values are for request-scoped data that crosses API boundaries, as the same documentation says: a request id, a trace span, the authenticated user. The database handle is not request-scoped; it goes in the handler's closure.

The access log needs the status code, and `ResponseWriter` does not tell you what was written. So the middleware wraps it:

```go
// statusRecorder remembers the status and size of the response it passes on.
type statusRecorder struct {
	http.ResponseWriter
	status int
	bytes  int
}

func (r *statusRecorder) WriteHeader(code int) {
	if r.status == 0 {
		r.status = code
	}
	r.ResponseWriter.WriteHeader(code)
}

func (r *statusRecorder) Write(b []byte) (int, error) {
	if r.status == 0 {
		r.status = http.StatusOK // an implicit 200, as net/http sends it
	}
	n, err := r.ResponseWriter.Write(b)
	r.bytes += n
	return n, err
}

// Unwrap lets http.ResponseController reach Flush, Hijack and the deadlines.
func (r *statusRecorder) Unwrap() http.ResponseWriter { return r.ResponseWriter }
```

```go
// Logging writes one line per request, after the handler has returned.
func Logging(log *slog.Logger) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			start := time.Now()
			rec := &statusRecorder{ResponseWriter: w}
			next.ServeHTTP(rec, r)
			if rec.status == 0 {
				rec.status = http.StatusOK // the handler wrote nothing at all
			}
			log.Info("request",
				"id", RequestIDFrom(r.Context()),
				"method", r.Method,
				"path", r.URL.Path,
				"status", rec.status,
				"bytes", rec.bytes,
				"dur", time.Since(start).Round(time.Millisecond))
		})
	}
}
```

Three details in the recorder are each a bug when missing. Without the `WriteHeader` override, the embedded writer's method is promoted and called directly, the recorder never sees the code, and every 404 is logged as whatever it was initialised to. Without the `Write` case, a handler that only writes a body has an implicit 200 that the recorder misses. And without `Unwrap`, streaming breaks, which needs a paragraph of its own.

### The wrapper hides the optional interfaces

`ResponseWriter` has three methods. Flushing, hijacking the connection for a WebSocket, and per-request deadlines live on other interfaces (`http.Flusher`, `http.Hijacker`) that the server's real writer also implements. Embedding the interface in a struct promotes only the interface's three methods, so a type assertion through the wrapper fails. Go 1.20 added `http.ResponseController` for exactly this; its release notes call the optional interfaces "not discoverable and clumsy to use". `NewResponseController` follows `Unwrap` methods down to a writer that supports the call. A handler that streams one server-sent event, behind each kind of wrapper:

```text
no wrapper:
    w.(http.Flusher): flushed
    ResponseController.Flush: flushed
wrapper without Unwrap:
    w.(http.Flusher): not a Flusher, nothing flushed
    ResponseController.Flush: feature not supported
wrapper with Unwrap:
    w.(http.Flusher): not a Flusher, nothing flushed
    ResponseController.Flush: flushed
```

The rule has two halves, and you need both. Middleware that wraps the writer adds `Unwrap`. Handlers call `http.NewResponseController(w).Flush()` rather than asserting `http.Flusher`, because the assertion fails behind any wrapper, with or without `Unwrap`. The symptom of getting it wrong is the worst kind: no error, just a server-sent-events endpoint that delivers everything at once when the response ends.

### Recovery, deadlines, and the order of the onion

```go
// Recover turns a panic in a handler into a 500 and one error line.
func Recover(log *slog.Logger) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			defer func() {
				v := recover()
				if v == nil {
					return
				}
				if v == http.ErrAbortHandler {
					panic(v) // net/http's own signal to drop the connection
				}
				log.Error("panic", "id", RequestIDFrom(r.Context()), "value", fmt.Sprint(v))
				http.Error(w, "internal error", http.StatusInternalServerError)
			}()
			next.ServeHTTP(w, r)
		})
	}
}

// Deadline gives every request a budget that handlers and the calls they make
// see through r.Context().
func Deadline(d time.Duration) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			ctx, cancel := context.WithTimeout(r.Context(), d)
			defer cancel()
			next.ServeHTTP(w, r.WithContext(ctx))
		})
	}
}
```

`Recover` re-panics `http.ErrAbortHandler`, the value `net/http` documents as the way to abort a response without a logged stack trace; swallowing it would turn a deliberate abort into a 500. Its 500 is a fixed string: the panic value goes to the log, never to the client. And it only protects the goroutine it runs on: a panic in a goroutine a handler started ends the process, recovery middleware or not (the [panics lesson](/learn/go/errors-and-types/panics-defer-and-cleanup) covers recovering at a boundary).

`Deadline` is the timeout middleware worth having. It does not answer for the handler; it puts a deadline on the context that every database call and outgoing request in the handler receives, and the handler decides what a timeout means for its response. `http.TimeoutHandler` is the standard library's alternative, and its documented limits are the reason it is not the default: it answers 503 itself, buffers the whole response so it cannot stream, does not support `Flusher` or `Hijacker`, and cannot stop a handler that ignores its context. The [concurrency in production](/learn/go/concurrency/concurrency-in-production) lesson traces a request budget shrinking through its calls.

The middleware wrap each other like layers of an onion: the first one applied is the innermost. The same four requests through two chains (the second section is the order a quick refactor produces):

```go
var h http.Handler = mux
h = Deadline(100 * time.Millisecond)(h)
h = Recover(log)(h)
h = Logging(log)(h)
h = WithRequestID(h)
```

```text
request id, then logging, then recovery, then the deadline:
level=INFO msg=request id=req-1 method=GET path=/ok status=200 bytes=3 dur=0s
level=INFO msg=request id=req-2 method=GET path=/missing status=404 bytes=19 dur=0s
level=ERROR msg=panic id=req-3 value="runtime error: index out of range [5] with length 2"
level=INFO msg=request id=req-3 method=GET path=/boom status=500 bytes=15 dur=0s
level=INFO msg=request id=req-4 method=GET path=/slow status=503 bytes=10 dur=101ms
recovery outside logging, request id inside it:
level=INFO msg=request id="" method=GET path=/ok status=200 bytes=3 dur=0s
level=INFO msg=request id="" method=GET path=/missing status=404 bytes=19 dur=0s
level=ERROR msg=panic id="" value="runtime error: index out of range [5] with length 2"
level=INFO msg=request id="" method=GET path=/slow status=503 bytes=10 dur=101ms
```

In the second chain, every id is empty, because `Logging` reads the context of the request it received, and the id is added further in. And the request that panicked has no access-log line at all: the panic unwound through `Logging` before it could write one, and `Recover`, outside it, turned it into a 500 that only the client saw. Dashboards built on the access log would show zero 5xx responses during an outage of that route. The rule the trace gives you:

| Layer (outermost first) | Why it sits there |
|---|---|
| Request id | Everything inside, logs included, can read it |
| Logging | Sees the final status of everything inside it, including the 500 that recovery writes |
| Recovery | Inside logging, so its 500 is logged; outside the handler, so it catches the handler's panic |
| Deadline, auth, per-route middleware | Close to the handler, so the budget is not spent in the layers above |

## Handlers that return errors

`ServeHTTP` returns nothing, so every handler ends each failure path with `http.Error(...)` and a `return`, and forgetting the `return` is a classic bug: the handler writes an error, then carries on and writes the success body after it. Many teams add a small adapter so that handlers return an error and one function turns errors into responses:

```go
// apiFunc is a handler that reports failure by returning it.
type apiFunc func(w http.ResponseWriter, r *http.Request) error

// ServeHTTP makes apiFunc an http.Handler, so it registers on any mux and
// composes with any middleware. It is the one place a returned error becomes
// a response.
func (f apiFunc) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	err := f(w, r)
	if err == nil {
		return
	}
	switch {
	case errors.Is(err, ErrNotFound):
		http.Error(w, "not found", http.StatusNotFound)
	default:
		slog.Error("request failed", "path", r.URL.Path, "err", err)
		http.Error(w, "internal error", http.StatusInternalServerError)
	}
}
```

It is `http.HandlerFunc`'s trick a second time: a function type with a method, so `mux.Handle("GET /orders/{id}", apiFunc(getOrder))` works and every middleware still applies. Echo's handler type is this idea built into a framework (`func(c echo.Context) error`). The adapter buys one place where errors become status codes, which is the Go counterpart of axum's single `IntoResponse`; what goes in that place, the error body, the codes and the mapping from domain errors, is [the next lesson's](/learn/go/services-in-go/json-and-apis) subject.

## The server: every zero is "no limit"

`http.ListenAndServe(addr, h)` builds a `Server` with every limit at its zero value, and the documentation of each timeout says zero (or negative) means no timeout. Construct the server yourself:

```go
func newServer(addr string, h http.Handler) *http.Server {
	return &http.Server{
		Addr:              addr,
		Handler:           http.MaxBytesHandler(h, 1<<20), // request bodies: 1 MiB
		ReadHeaderTimeout: 5 * time.Second,                // slow or silent clients
		ReadTimeout:       30 * time.Second,               // the whole request, body included
		WriteTimeout:      60 * time.Second,               // longest response you mean to send
		IdleTimeout:       120 * time.Second,              // above the load balancer's idle timeout
		MaxHeaderBytes:    64 << 10,                       // 64 KiB of request line and headers
	}
}
```

| Field | Bounds | Default | Starting value | The incident it prevents |
|---|---|---|---|---|
| `ReadHeaderTimeout` | Reading the request line and headers | `ReadTimeout`, else none | 5 to 10 s | Slowloris: clients that connect and dribble headers hold a goroutine and a file descriptor each, forever |
| `ReadTimeout` | Reading the whole request, body included | none | Longest upload you accept | A slow body upload pinning a handler; too short and large uploads fail |
| `WriteTimeout` | From the end of the headers to the end of the response | none | Longest response you mean to send | A client that stops reading; too short and it cuts off downloads and streams |
| `IdleTimeout` | Waiting for the next request on a keep-alive connection | `ReadTimeout`, else none | Longer than the proxy's idle timeout | Idle connections accumulating; set shorter than the proxy's and the proxy sends requests on closing connections (502s) |
| `MaxHeaderBytes` | Request line and headers | 1 MiB | 16 to 64 KiB | Memory per connection under header-stuffing; measured, a 100 KB header against this server got `431 Request Header Fields Too Large` |
| `MaxHeaderValueCount` (Go 1.27) | Number of header values | 500 | The default | Requests with thousands of header lines |

The [concurrency in production](/learn/go/concurrency/concurrency-in-production) lesson measured the first row: 1,000 silent clients held 1,001 server goroutines indefinitely without `ReadHeaderTimeout`, and one second later with it. `ReadTimeout` and `WriteTimeout` are blunt because they are the same for every route; the documentation itself steers you to `ReadHeaderTimeout` plus per-handler decisions. A handler that legitimately streams for ten minutes lifts its own write deadline with `http.NewResponseController(w).SetWriteDeadline(time.Time{})`, the example Go 1.20's release notes give for it.

None of the timeouts limits a request body's size. `http.MaxBytesHandler` wraps every request body in `http.MaxBytesReader`, which returns a `*http.MaxBytesError` past the limit and tells the server to close the connection afterwards; the JSON lesson turns that error into a 413. Graceful shutdown is the other half of a server's lifecycle: `Shutdown` closes the listeners, closes idle connections and waits for active requests, and `ListenAndServe` returns `http.ErrServerClosed` as soon as it starts, so `main` must wait for `Shutdown` itself. The example's `run` function does that; the full sequence, readiness first and then the drain, with the deadline Kubernetes gives you, is in [concurrency in production](/learn/go/concurrency/concurrency-in-production).

### The package-level globals

`http.HandleFunc` and `http.Handle` register on `http.DefaultServeMux`, and a nil handler means that mux. Any package in your binary can add routes to it from an `init` function. `net/http/pprof` documents that it registers its handlers there on import, and `expvar` registers `/debug/vars`, which publishes `os.Args`. The habit served both, through a dependency's import. Give the service its own mux, and serve pprof deliberately on an internal port (the module's observability lesson does that). `http.DefaultClient` is the other global: its `Timeout` is zero, so a request to a server that accepts and never answers waits forever, and any package can change its shared transport. Services construct their own `http.Client` with a `Timeout`. Reviewers reject both globals for the same reason: behaviour that depends on what every other package in the binary did.

### HTTP/2 and TLS

`ListenAndServeTLS` (or `ServeTLS`) negotiates HTTP/2 through TLS's ALPN automatically; you write no HTTP/2 code, and handlers see the same `Handler` interface. Most services do not terminate TLS themselves: a load balancer or ingress does, and speaks HTTP/1.1 to the Go process. For HTTP/2 without TLS behind a proxy (gRPC-style traffic, mostly), Go 1.24 added `Server.Protocols`; `SetUnencryptedHTTP2(true)` accepts h2c with prior knowledge on the same port as HTTP/1, and the release notes say the deprecated `Upgrade: h2c` header is not supported. Go 1.27's HTTP/2 server also honours RFC 9218 client priorities by default, with `DisableClientPriority` to turn that off.

## What one request costs

A trivial handler (`GET /hello` writes six bytes), benchmarked with `testing.Benchmark` on this track's machine (Go 1.27.1, a 32-thread Ryzen 9 9950X3D under WSL2, which was shared and busy: load average 14 to 18). "httptest" calls `ServeHTTP` directly with a new recorder per request; "loopback" is a real `http.Server` on 127.0.0.1 and an `http.Client` reusing one keep-alive connection, one request at a time. The middleware are request id (generating a UUID), logging to a discarded `slog` handler, and recovery:

| Path | Time per request: median of five runs (range) | Allocations | Bytes |
|---|---|---|---|
| httptest, mux only | 3.2 µs (2.9 to 13) | 19 | 6.0 KiB |
| httptest, three middleware | 4.3 µs (4.1 to 17) | 29 | 6.6 KiB |
| loopback, mux only | 0.44 ms (0.38 to 0.48) | 71 | 6.1 KiB |
| loopback, three middleware | 0.48 ms (0.41 to 0.52) | 88 | 7.5 KiB |

Three readings. Three layers of middleware cost about a microsecond, ten small allocations and 600 bytes; the round trip through the kernel, the server's connection goroutine and the client costs a hundred times more, and on this busy virtual machine the difference between the loopback rows is inside the noise (one outlier run took four times the median in memory). So middleware is not where a Go service's latency goes, and "the standard library is slow, use fasthttp" is a claim about the remaining two orders of magnitude, measured on someone else's workload. And the in-memory path that the exercises use is the same code the server runs, minus the network: a handler tested through `ServeHTTP` is tested for real.

## What the community settled on, and where it still argues

Since 1.22 the community's default for a new service is the standard library. The Go blog post says the new patterns mean "one fewer dependency for many projects", and adds that third-party routers "remain a fine choice" for programs with advanced routing needs. Alex Edwards' ["Which Go router should I use?"](https://www.alexedwards.net/blog/which-go-router-should-i-use) (updated 2025), the most cited comparison, opens its advice with "If you can use `http.ServeMux`, you probably should", and names chi for route-specific middleware groups and complex matching. Mat Ryer's post builds a whole service on `http.NewServeMux`.

The disagreement is about everything that is not `net/http`:

| | Standard `ServeMux` | chi | gin, echo | fiber |
|---|---|---|---|---|
| Handler type | `http.Handler` | `http.Handler` | Their own: `func(*gin.Context)`, `func(echo.Context) error` | Its own: `func(fiber.Ctx) error` |
| A plain `http.Handler` plugs in | yes | yes | Through wrappers (`gin.WrapH`, `echo.WrapHandler`) | No |
| Groups, per-route middleware, constraints | no | yes | yes | yes |
| Built on | `net/http` | `net/http` | `net/http` | fasthttp, a different HTTP implementation |

chi's distinguishing property is that it adds what the standard mux lacks without leaving the ecosystem: its handlers and middleware are plain `http.Handler`s, and current v5 releases also set `r.PathValue` (checked in v5.5.0), so handlers written for the standard mux move between them unchanged. gin and echo replace the handler type with their own context, which is convenient (binding, rendering, error returns) and means every middleware and every test helper you write is theirs, not Go's. fiber goes further and runs on fasthttp, whose own README says "For most cases `net/http` is much better" and that its API is not identical to `net/http`'s.

This course's position: start with `http.ServeMux`, your own small middleware, and `func(http.Handler) http.Handler` everywhere. Add chi when the route table grows groups with different middleware, or when you need constraints or custom 405 bodies, because it costs nothing in compatibility. Do not start a new service on gin, echo or fiber. In a codebase that already uses one, follow it: consistency within a codebase beats the course's preference.

## When to break the rule

- **The codebase already chose.** A team on gin with fifty services does not get a stdlib-only service number fifty-one; the cost of two idioms is higher than the cost of gin.
- **Measured extreme throughput.** If a profile shows `net/http`'s per-request allocations dominating a proxy doing hundreds of thousands of tiny requests per second, fasthttp is the documented answer for that edge case, with its rules (no holding the request context after the handler returns, no `http.Handler` middleware).
- **Health checks outside the stack.** `/healthz` often skips logging and auth so that probe traffic does not flood the access log: mount it on the outer mux, beside the wrapped one.
- **`TimeoutHandler` for a handler you do not control.** When a third-party handler ignores its context, a 503 from `TimeoutHandler` at least answers the client, though the handler's goroutine keeps running.

## How it fails in production

**File descriptors run out and the service stops accepting.** Symptom: `accept: too many open files` in the logs, connection counts at the ulimit, CPU idle. Diagnosis: a goroutine dump shows thousands of `net/http.(*conn).serve` goroutines parked reading request headers; the server was built with `ListenAndServe` and has no `ReadHeaderTimeout`. Fix: construct the `http.Server` with the limits above, and add a reviewer check for bare `ListenAndServe`.

**The error-rate dashboard shows nothing during an outage.** Symptom: customers report failures; the access-log dashboards show 200s, or no requests at all for the failing route. Diagnosis: the status recorder lacks a `WriteHeader` override (every response logged as 200), or recovery sits outside logging (panicking requests produce no access-log line, as traced above). Fix: the recorder with `WriteHeader`, `Write` and `Unwrap`, recovery inside logging, and a test that a panicking handler produces exactly one log line with status 500, which the first exercise is.

**Server-sent events arrive all at once after a middleware change.** Symptom: a live progress endpoint shows nothing for a minute, then everything. Diagnosis: someone added a wrapping middleware without `Unwrap`, or the handler asserts `http.Flusher` and silently skips flushing when the assertion fails. Fix: `Unwrap` on every wrapper, `http.NewResponseController` in handlers, and an error check on its `Flush`.

**Profiles and command-line flags are reachable from the internet.** Symptom: a security report quoting `/debug/pprof/cmdline` output, sometimes including a secret passed as a flag. Diagnosis: the service serves `http.DefaultServeMux`, and a dependency imported `net/http/pprof` or `expvar`. Fix: the service's own mux; pprof on a separate listener bound to an internal interface; secrets from the environment, not flags.

## What a reviewer flags

- **`http.ListenAndServe` or `&http.Server{}` without timeouts.** Fix: an `http.Server` with `ReadHeaderTimeout`, `IdleTimeout` and a deliberate value for the rest.
- **`http.HandleFunc`, `http.Handle` or a nil handler.** Fix: `http.NewServeMux()` and pass it explicitly.
- **`strings.TrimPrefix(r.URL.Path, …)` or `r.Method ==` in a handler.** Fix: a pattern with a method and a wildcard, and `r.PathValue`.
- **`GET /` meant as the home page.** Fix: `GET /{$}`; `GET /` matches every unclaimed GET.
- **A `ResponseWriter` wrapper without `WriteHeader`, `Write` and `Unwrap`.** Fix: all three, and a test for the status it records.
- **`w.(http.Flusher)` in a handler.** Fix: `http.NewResponseController(w).Flush()`, with its error checked.
- **A string, or any built-in type, as a context key.** Fix: an unexported key type and an exported accessor. Staticcheck's SA1029 reports it.
- **Recovery outside logging, or a request id applied inside logging.** Fix: request id, logging, recovery, then the rest, outermost first.
- **`http.Error(w, err.Error(), 500)`.** Fix: a fixed message to the client, the error to the log (the next lesson's subject).
- **A goroutine in a handler that writes to `w` after the handler returns.** Fix: finish all writes before returning; hand background work to something that owns it.

## Exercises

Both exercises run in the sandbox the way the lesson ran its examples: handlers are called through `ServeHTTP` with `httptest.NewRecorder`, so there are no sockets, and a panic that escapes your middleware fails the test that caused it.

```exercise
id: middleware-that-tells-the-truth
title: "Fix it: middleware that loses the status, the id and the panic"
prompt: |
  `Chain` wraps a service's handlers in three middleware: a request id, an
  access log and panic recovery. Each one looks right on its own, and the
  happy path works. The access log is wrong in three ways: it records 200
  for a 404, it never has the request id, and a request whose handler
  panics produces no log line at all. A streaming handler behind it can no
  longer flush. And staticcheck reports the context key.

  Fix the middleware so that:

  - each request produces exactly one `Entry`, with the status the client
    received (including an implicit 200 and the 500 written after a panic)
    and the request id the handler saw;
  - `http.NewResponseController(w).Flush()` works through the chain;
  - the context key cannot collide with another package's.

  Keep the function names and signatures. Done when the tests pass and
  staticcheck is quiet.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"net/http"
    	"strconv"
    	"sync/atomic"
    )

    // Entry is one access-log line.
    type Entry struct {
    	RequestID string
    	Method    string
    	Path      string
    	Status    int
    }

    var lastID atomic.Int64

    // WithRequestID stores the caller's X-Request-Id, or a new id, in the
    // request's context, and echoes it on the response.
    func WithRequestID(next http.Handler) http.Handler {
    	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
    		id := r.Header.Get("X-Request-Id")
    		if id == "" {
    			id = "gen-" + strconv.FormatInt(lastID.Add(1), 10)
    		}
    		w.Header().Set("X-Request-Id", id)
    		ctx := context.WithValue(r.Context(), "request-id", id)
    		next.ServeHTTP(w, r.WithContext(ctx))
    	})
    }

    // RequestID returns the id WithRequestID stored in r's context, or "".
    func RequestID(r *http.Request) string {
    	id, _ := r.Context().Value("request-id").(string)
    	return id
    }

    type statusRecorder struct {
    	http.ResponseWriter
    	status int
    }

    // Logging calls log once per request, after the handler has returned, with
    // the status the client received.
    func Logging(log func(Entry)) func(http.Handler) http.Handler {
    	return func(next http.Handler) http.Handler {
    		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
    			rec := &statusRecorder{ResponseWriter: w, status: http.StatusOK}
    			next.ServeHTTP(rec, r)
    			log(Entry{RequestID(r), r.Method, r.URL.Path, rec.status})
    		})
    	}
    }

    // Recover turns a panic in a handler into a 500.
    func Recover(next http.Handler) http.Handler {
    	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
    		defer func() {
    			if v := recover(); v != nil {
    				http.Error(w, "internal error", http.StatusInternalServerError)
    			}
    		}()
    		next.ServeHTTP(w, r)
    	})
    }

    // Chain wraps h in the service's middleware.
    func Chain(h http.Handler, log func(Entry)) http.Handler {
    	return Recover(Logging(log)(WithRequestID(h)))
    }
test_file:
  go: |
    package exercise

    import (
    	"fmt"
    	"net/http"
    	"net/http/httptest"
    	"strings"
    	"testing"
    )

    // serve sends one GET request through Chain(h) and returns the response and
    // every access-log entry the chain wrote.
    func serve(t *testing.T, h http.HandlerFunc, requestID string) (*httptest.ResponseRecorder, []Entry) {
    	t.Helper()
    	var entries []Entry
    	chain := Chain(h, func(e Entry) { entries = append(entries, e) })
    	req := httptest.NewRequest("GET", "/orders/7", nil)
    	if requestID != "" {
    		req.Header.Set("X-Request-Id", requestID)
    	}
    	rec := httptest.NewRecorder()
    	func() {
    		defer func() {
    			if v := recover(); v != nil {
    				t.Errorf("the handler's panic escaped the middleware: %v", v)
    			}
    		}()
    		chain.ServeHTTP(rec, req)
    	}()
    	return rec, entries
    }

    // onlyEntry fails the test unless exactly one entry was logged.
    func onlyEntry(t *testing.T, entries []Entry) Entry {
    	t.Helper()
    	if len(entries) != 1 {
    		t.Fatalf("access-log entries for one request: %d %v, want exactly 1", len(entries), entries)
    	}
    	return entries[0]
    }

    func TestLogsTheStatusTheClientReceived(t *testing.T) {
    	rec, entries := serve(t, func(w http.ResponseWriter, r *http.Request) {
    		http.Error(w, "no such order", http.StatusNotFound)
    	}, "req-1")
    	if rec.Code != http.StatusNotFound {
    		t.Errorf("client received %d, want 404", rec.Code)
    	}
    	if e := onlyEntry(t, entries); e.Status != http.StatusNotFound {
    		t.Errorf("logged status %d for a response the client received as %d, want 404", e.Status, rec.Code)
    	}
    }

    func TestLogsAnImplicit200(t *testing.T) {
    	_, entries := serve(t, func(w http.ResponseWriter, r *http.Request) {
    		fmt.Fprintln(w, "order 7")
    	}, "req-1")
    	if e := onlyEntry(t, entries); e.Status != http.StatusOK {
    		t.Errorf("logged status %d for a handler that only wrote a body, want 200", e.Status)
    	}
    }

    func TestLogLinesCarryTheRequestID(t *testing.T) {
    	rec, entries := serve(t, func(w http.ResponseWriter, r *http.Request) {
    		fmt.Fprintln(w, "order 7")
    	}, "req-42")
    	e := onlyEntry(t, entries)
    	if e.RequestID != "req-42" {
    		t.Errorf("log entry RequestID = %q, want %q (the caller's X-Request-Id)", e.RequestID, "req-42")
    	}
    	if got := rec.Header().Get("X-Request-Id"); got != "req-42" {
    		t.Errorf("response X-Request-Id = %q, want %q", got, "req-42")
    	}
    	if e.Method != "GET" || e.Path != "/orders/7" {
    		t.Errorf("log entry = %+v, want method GET and path /orders/7", e)
    	}
    }

    func TestGeneratesARequestIDWhenTheCallerSentNone(t *testing.T) {
    	var seen string
    	rec, entries := serve(t, func(w http.ResponseWriter, r *http.Request) {
    		seen = RequestID(r)
    	}, "")
    	e := onlyEntry(t, entries)
    	if seen == "" || e.RequestID != seen || rec.Header().Get("X-Request-Id") != seen {
    		t.Errorf("handler saw id %q, log has %q, response header has %q; want the same non-empty id in all three",
    			seen, e.RequestID, rec.Header().Get("X-Request-Id"))
    	}
    }

    func TestAPanicBecomesALogged500(t *testing.T) {
    	rec, entries := serve(t, func(w http.ResponseWriter, r *http.Request) {
    		var lines []string
    		fmt.Fprintln(w, lines[3]) // a bug in the handler
    	}, "req-1")
    	if rec.Code != http.StatusInternalServerError {
    		t.Errorf("client received %d after a panic, want 500", rec.Code)
    	}
    	if strings.Contains(rec.Body.String(), "index out of range") {
    		t.Errorf("the 500's body %q leaks the panic; want a fixed message", rec.Body.String())
    	}
    	e := onlyEntry(t, entries)
    	if e.Status != http.StatusInternalServerError || e.RequestID != "req-1" {
    		t.Errorf("log entry for the panicking request = %+v, want status 500 and request id req-1", e)
    	}
    }

    func TestStreamingHandlersCanStillFlush(t *testing.T) {
    	var flushErr error
    	rec, _ := serve(t, func(w http.ResponseWriter, r *http.Request) {
    		fmt.Fprint(w, "data: 1\n\n")
    		flushErr = http.NewResponseController(w).Flush()
    	}, "req-1")
    	if flushErr != nil || !rec.Flushed {
    		t.Errorf("ResponseController.Flush through the middleware: err = %v, flushed = %v; want nil, true", flushErr, rec.Flushed)
    	}
    }
hints:
  - "A struct that embeds `http.ResponseWriter` only sees the calls it overrides. Which method sets the status? What status does a handler that only calls `Write` send?"
  - "`http.NewResponseController` looks for an `Unwrap() http.ResponseWriter` method on wrappers."
  - "Middleware wrap like an onion: the first applied is the innermost. Which layer must be outside which for the log to see the request id and the 500 that recovery writes?"
  - "A context key of an unexported type, such as `type ctxKey struct{}`, can never equal another package's key."
```

```exercise
id: routes-as-patterns
title: "Make it idiomatic: let the mux do the routing"
prompt: |
  `NewRouter` routes an orders service the way the opening of this lesson
  did: one handler that compares `r.URL.Path`, trims prefixes, checks
  `r.Method` in a `switch`, and writes its own 405s and `Allow` headers.
  It is correct, and every test passes: wrong methods get a 405 with the
  right `Allow`, extra path segments get a 404, `HEAD` works wherever
  `GET` does.

  Rewrite it with Go 1.22 `ServeMux` patterns: one registration per route,
  with the method and a `{id}` wildcard in the pattern, one small handler
  per route, and the id read with `r.PathValue`. The mux then produces the
  405s, the `Allow` headers and the `HEAD` handling itself.

  Done when the tests still pass and the checks are quiet: this exercise
  forbids reading `r.URL` (or `r.RequestURI`) and `r.Method` in your file,
  and importing `strings`. Leave `Store` as it is.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"fmt"
    	"net/http"
    	"strconv"
    	"strings"
    	"sync"
    )

    // Store holds orders in memory.
    type Store struct {
    	mu     sync.Mutex
    	orders map[int]string
    	next   int
    }

    func NewStore() *Store { return &Store{orders: map[int]string{}, next: 1} }

    func (s *Store) Add(item string) int {
    	s.mu.Lock()
    	defer s.mu.Unlock()
    	id := s.next
    	s.next++
    	s.orders[id] = item
    	return id
    }

    func (s *Store) Get(id int) (string, bool) {
    	s.mu.Lock()
    	defer s.mu.Unlock()
    	item, ok := s.orders[id]
    	return item, ok
    }

    func (s *Store) Delete(id int) {
    	s.mu.Lock()
    	defer s.mu.Unlock()
    	delete(s.orders, id)
    }

    // NewRouter returns the service's routes:
    //
    //	GET    /            a banner
    //	POST   /orders      create an order from the "item" form value
    //	GET    /orders/{id} one order
    //	DELETE /orders/{id} delete an order
    func NewRouter(s *Store) http.Handler {
    	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
    		path := r.URL.Path
    		if path == "/" {
    			if r.Method != "GET" && r.Method != "HEAD" {
    				w.Header().Set("Allow", "GET, HEAD")
    				http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
    				return
    			}
    			fmt.Fprintln(w, "orders service")
    			return
    		}
    		if path == "/orders" {
    			if r.Method != "POST" {
    				w.Header().Set("Allow", "POST")
    				http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
    				return
    			}
    			id := s.Add(r.FormValue("item"))
    			w.Header().Set("Location", "/orders/"+strconv.Itoa(id))
    			w.WriteHeader(http.StatusCreated)
    			return
    		}
    		if strings.HasPrefix(path, "/orders/") {
    			rest := strings.TrimPrefix(path, "/orders/")
    			if strings.Contains(rest, "/") {
    				http.NotFound(w, r)
    				return
    			}
    			id, err := strconv.Atoi(rest)
    			if err != nil {
    				http.NotFound(w, r)
    				return
    			}
    			switch r.Method {
    			case "GET", "HEAD":
    				item, ok := s.Get(id)
    				if !ok {
    					http.NotFound(w, r)
    					return
    				}
    				fmt.Fprintln(w, item)
    			case "DELETE":
    				s.Delete(id)
    				w.WriteHeader(http.StatusNoContent)
    			default:
    				w.Header().Set("Allow", "DELETE, GET, HEAD")
    				http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
    			}
    			return
    		}
    		http.NotFound(w, r)
    	})
    }
test_file:
  go: |
    package exercise

    import (
    	"net/http"
    	"net/http/httptest"
    	"net/url"
    	"slices"
    	"strings"
    	"testing"
    )

    // do sends one request to NewRouter(s) and returns the response.
    func do(s *Store, method, target string, form url.Values) *httptest.ResponseRecorder {
    	var req *http.Request
    	if form != nil {
    		req = httptest.NewRequest(method, target, strings.NewReader(form.Encode()))
    		req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
    	} else {
    		req = httptest.NewRequest(method, target, nil)
    	}
    	rec := httptest.NewRecorder()
    	NewRouter(s).ServeHTTP(rec, req)
    	return rec
    }

    // allowed returns the methods in an Allow header, sorted.
    func allowed(h http.Header) []string {
    	var methods []string
    	for m := range strings.SplitSeq(h.Get("Allow"), ",") {
    		if m = strings.TrimSpace(m); m != "" {
    			methods = append(methods, m)
    		}
    	}
    	slices.Sort(methods)
    	return methods
    }

    func TestCreateThenGet(t *testing.T) {
    	s := NewStore()
    	rec := do(s, "POST", "/orders", url.Values{"item": {"teapot"}})
    	if rec.Code != http.StatusCreated || rec.Header().Get("Location") != "/orders/1" {
    		t.Fatalf("POST /orders = %d, Location %q; want 201, /orders/1", rec.Code, rec.Header().Get("Location"))
    	}
    	rec = do(s, "GET", "/orders/1", nil)
    	if rec.Code != http.StatusOK || strings.TrimSpace(rec.Body.String()) != "teapot" {
    		t.Errorf("GET /orders/1 = %d %q, want 200 \"teapot\"", rec.Code, rec.Body.String())
    	}
    	if rec := do(s, "HEAD", "/orders/1", nil); rec.Code != http.StatusOK {
    		t.Errorf("HEAD /orders/1 = %d, want 200 (a GET route answers HEAD)", rec.Code)
    	}
    }

    func TestDelete(t *testing.T) {
    	s := NewStore()
    	s.Add("teapot")
    	if rec := do(s, "DELETE", "/orders/1", nil); rec.Code != http.StatusNoContent {
    		t.Errorf("DELETE /orders/1 = %d, want 204", rec.Code)
    	}
    	if rec := do(s, "GET", "/orders/1", nil); rec.Code != http.StatusNotFound {
    		t.Errorf("GET /orders/1 after DELETE = %d, want 404", rec.Code)
    	}
    }

    func TestUnknownPathsAre404(t *testing.T) {
    	s := NewStore()
    	s.Add("teapot")
    	for _, target := range []string{"/orders/2", "/orders/abc", "/orders/1/items", "/nope"} {
    		if rec := do(s, "GET", target, nil); rec.Code != http.StatusNotFound {
    			t.Errorf("GET %s = %d, want 404", target, rec.Code)
    		}
    	}
    }

    func TestWrongMethodIs405WithAllow(t *testing.T) {
    	s := NewStore()
    	s.Add("teapot")
    	cases := []struct {
    		method, target string
    		allow          []string
    	}{
    		{"PUT", "/orders/1", []string{"DELETE", "GET", "HEAD"}},
    		{"POST", "/orders/1", []string{"DELETE", "GET", "HEAD"}},
    		{"GET", "/orders", []string{"POST"}},
    		{"DELETE", "/", []string{"GET", "HEAD"}},
    	}
    	for _, c := range cases {
    		rec := do(s, c.method, c.target, nil)
    		if rec.Code != http.StatusMethodNotAllowed {
    			t.Errorf("%s %s = %d, want 405", c.method, c.target, rec.Code)
    		}
    		if got := allowed(rec.Header()); !slices.Equal(got, c.allow) {
    			t.Errorf("%s %s: Allow = %v, want %v", c.method, c.target, got, c.allow)
    		}
    	}
    }

    func TestBanner(t *testing.T) {
    	if rec := do(NewStore(), "GET", "/", nil); rec.Code != http.StatusOK || !strings.Contains(rec.Body.String(), "orders service") {
    		t.Errorf("GET / = %d %q, want 200 and the banner", rec.Code, rec.Body.String())
    	}
    }
forbid:
  - pattern: '\.URL\b|\.RequestURI\b'
    message: "Read path parameters with r.PathValue; the mux has already matched the path."
  - pattern: '\.Method\b'
    message: "Put the method in the pattern (\"GET /orders/{id}\"); the mux then answers 405 with an Allow header for you."
  - pattern: '"strings"'
    message: "No string surgery on the path: wildcards in the patterns do the parsing."
hints:
  - "A pattern looks like `\"GET /orders/{id}\"`. Register `POST /orders` and `DELETE /orders/{id}` the same way."
  - "Which pattern matches only `/` and nothing below it? Plain `GET /` matches every unclaimed GET request."
  - "`r.PathValue(\"id\")` returns a string; `strconv.Atoi` still decides whether it is a number."
```

## Senior signals

- You treat `http.Handler` as the unit of composition: muxes, middleware, adapters and routers are all handlers, and you keep it that way by choosing libraries that do too.
- You write routes as Go 1.22 patterns with methods, explain precedence as "the most specific pattern wins, registration order never matters", and know a conflict panics at start-up.
- You can name what the standard mux still lacks (groups, constraints, custom 405 bodies) and add chi for those reasons, not by habit.
- You order middleware deliberately (request id, logging, recovery, then the rest) and can explain from the onion why the other orders lose ids or whole log lines.
- Your `ResponseWriter` wrappers record `WriteHeader` and implicit 200s and implement `Unwrap`, and your handlers use `ResponseController`.
- You never ship a server with zero timeouts, and you can say which incident each limit prevents.
- You keep `DefaultServeMux` and `DefaultClient` out of services because their behaviour depends on every other package in the binary.
- You know where a request's time goes: about a microsecond in routing and middleware, the rest in the network and the handler's own calls.

## Check yourself

```quiz
- q: |-
    What does this program print?

    ```go
    mux := http.NewServeMux()
    mux.HandleFunc("GET /", func(w http.ResponseWriter, r *http.Request) {
    	fmt.Fprintln(w, "home page")
    })
    mux.HandleFunc("GET /users/{id}", func(w http.ResponseWriter, r *http.Request) {
    	fmt.Fprintln(w, "user", r.PathValue("id"))
    })

    rec := httptest.NewRecorder()
    mux.ServeHTTP(rec, httptest.NewRequest("GET", "/admin/delete-everything", nil))
    fmt.Print(rec.Code, " ", rec.Body.String())
    ```
  options: ["`200 home page`", "`301` to `/admin/delete-everything/`", "`405 Method Not Allowed`", "`404 404 page not found`"]
  answer: 0
  explanation: >-
    A pattern ending in a slash matches the whole subtree, so `GET /` matches every GET request that no more specific pattern claims, and the home page answers for /admin/delete-everything with a 200. The intuition from Flask, where "/" is an exact route, says 404. To match only the root, write `GET /{$}`; then unmatched paths get the mux's 404.
- q: |-
    What happens when this code runs?

    ```go
    mux := http.NewServeMux()
    mux.HandleFunc("GET /items/{id}", show)
    mux.HandleFunc("/items/new", form)
    fmt.Println("registered")
    ```
  options: ["It panics on the second `HandleFunc`: the patterns conflict", "It prints `registered`; `/items/new` wins because its path is more specific", "It prints `registered`; `/items/new` wins for GET because it was registered last", "It prints `registered`; `GET /items/{id}` wins for GET because it names a method"]
  answer: 0
  explanation: >-
    Both patterns match GET /items/new. The first is more specific in its method, the second in its path, so neither matches a strict subset of the other's requests, and the mux refuses to guess: registration panics with a message saying the method-less pattern matches more methods but has a more specific path. Registration order never decides precedence. Writing the second as `GET /items/new` resolves it, because then it is strictly more specific.
- q: |-
    A handler panics. The service's chain is built like this, outermost last. What does the access log (written by `Logging`) record for that request?

    ```go
    h = mux
    h = Deadline(100 * time.Millisecond)(h)
    h = WithRequestID(h)
    h = Logging(log)(h)
    h = Recover(log)(h)
    ```
  options: ["One line with status 500 and the request id", "One line with status 500 and an empty request id", "One line with status 200, the recorder's default", "No line at all for that request"]
  answer: 3
  explanation: >-
    The panic unwinds through Logging before it writes its line, and is only stopped by Recover, which sits outside it; the client gets a 500 that the access log never sees. Measured in the lesson, the panicking request simply vanished from the log. The ids of the other requests are empty too, because WithRequestID sits inside Logging. Request id, logging, then recovery, outermost first, fixes both.
- q: |-
    What does this print?

    ```go
    type recorder struct {
    	http.ResponseWriter
    	status int
    }

    func (r *recorder) WriteHeader(code int) {
    	r.status = code
    	r.ResponseWriter.WriteHeader(code)
    }

    func main() {
    	var w http.ResponseWriter = &recorder{ResponseWriter: httptest.NewRecorder()}
    	fmt.Fprint(w, "data: 1\n\n")
    	err := http.NewResponseController(w).Flush()
    	fmt.Println(err)
    }
    ```
  options: ["`<nil>`, because ResponseController flushes any writer", "`feature not supported`, because the wrapper hides Flush", "`<nil>`, because embedding promotes the recorder's Flush", "It does not compile: recorder lacks a Flush method"]
  answer: 1
  explanation: >-
    Embedding the ResponseWriter interface promotes only its three methods, not Flush, which the underlying recorder has but the interface does not declare. ResponseController looks for Flush on the value and then follows an Unwrap method; this wrapper has neither, so Flush returns an error matching http.ErrNotSupported. Adding `func (r *recorder) Unwrap() http.ResponseWriter` makes the same call flush.
- q: |-
    A service is started like this. Which change does a reviewer ask for first?

    ```go
    func main() {
    	mux := http.NewServeMux()
    	mux.Handle("POST /upload", http.TimeoutHandler(upload(), 30*time.Second, "timed out"))
    	log.Fatal(http.ListenAndServe(":8080", mux))
    }
    ```
  options: ["Wrap the whole mux in `TimeoutHandler` instead of one route", "Raise `GOMAXPROCS` so slow clients cannot block the server", "Build an `http.Server` with `ReadHeaderTimeout` and the other limits set", "Register the routes on `http.DefaultServeMux` so pprof is available"]
  answer: 2
  explanation: >-
    ListenAndServe builds a server whose timeouts are all zero, which means none, so a client that connects and never finishes its headers holds a goroutine and a file descriptor forever. TimeoutHandler only starts once a handler runs, after the headers have been read, so it bounds nothing before that, and moving it to the whole mux does not help. DefaultServeMux would add a global, not a limit, and GOMAXPROCS has nothing to do with parked connections.
```
