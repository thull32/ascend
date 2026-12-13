---
slug: structure-and-dependency-injection
title: "Structure and dependency injection: main, run, NewServer and interfaces at the seams"
description: "How a Go service is put together by hand, on purpose: main that only calls a testable run, constructors that take every dependency, a NewServer that returns the routed handler, small interfaces defined by their consumers, goroutines owned by an errgroup and shut down in order, a 132-line Python-shaped main.go restructured step by step, and what wire, fx and dig offer instead."
minutes: 45
difficulty: medium
tags: [go, golang, dependency-injection, architecture, interfaces, testing, errgroup, graceful-shutdown, project-layout, wire, fx]
---
A FastAPI service gets its dependencies from two places: module-level objects created on import, and `Depends`, a container that resolves a function's parameters on every request:

```python
engine = create_engine(os.environ["DATABASE_URL"])  # runs on import
app = FastAPI()

def get_db():
    with Session(engine) as session:
        yield session

@app.get("/orders/{order_id}")
def get_order(order_id: int, db: Session = Depends(get_db)):
    ...
```

Tests swap a dependency through `app.dependency_overrides`, a mutable registry on the global `app`. Go has neither import-time objects with a container behind them nor a decorator to register a route, so the first Go version of this service reaches for the nearest equivalents: package variables, an `init` function, and the default mux.

```go
func init() {
	logger = slog.New(slog.NewJSONHandler(os.Stdout, nil))
	addr = GetEnv("ADDR", ":8080")
	expireAfter, _ = time.ParseDuration(GetEnv("EXPIRE_AFTER", "30m"))
	var err error
	db, err = sql.Open("pgx", os.Getenv("DATABASE_URL"))
	Must(err)
}
```

```go
func main() {
	http.HandleFunc("POST /orders", createOrder)
	http.HandleFunc("GET /orders/{id}", getOrder)
	go expirePending()
	logger.Info("listening", "addr", addr)
	log.Fatal(http.ListenAndServe(addr, nil))
}
```

The whole file is 132 lines: the two handlers read `db` and `logger` from package variables, a `utils` package supplies `GetEnv`, `WriteJSON` and `Must`, and `expirePending` loops over `time.Tick` forever. It works. The review comments are about everything around "works":

- **Nothing can be tested without Postgres.** `getOrder` calls `db` directly, and `db` is whatever `init` opened. A test that wants a fake has to assign to the package variable, and then every test in the package shares it.
- **`init` runs for every importer.** Any test binary that imports this package reads the environment and opens a pool before its first test, and `Must` calls `log.Fatal`, which exits without running deferred functions.
- **Nobody owns the goroutine.** `expirePending` cannot be stopped, so there is no graceful shutdown: on SIGTERM the process dies mid-`UPDATE`, and the server drops in-flight requests ([goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes) is the general rule).
- **The default mux is global state**, which any imported package can register on ([packages and naming](/learn/go/the-go-way/packages-and-naming) shows pprof doing it).
- **`utils` says nothing** about what is in it, and every package ends up importing it.

This lesson restructures that file into the shape most Go teams have converged on: dependencies wired by hand in `main`, a `run` function you can call from a test, constructors that take what they need, and interfaces only at the seams that need them. It builds on [methods and interfaces](/learn/go/the-go-way/methods-and-interfaces), the lessons of the concurrency module, and the configuration and logging of [the previous lesson](/learn/go/services-in-go/configuration-logging-and-observability).

## The shape: `main`, `run`, `NewServer`

Mat Ryer's essay [*How I write HTTP services in Go after 13 years*](https://grafana.com/blog/2024/02/09/how-i-write-http-services-in-go-after-13-years/) (2024) is a widely cited statement of the shape, and Google's best practices, "Global state", argue for it from first principles. Three functions carry it.

**`main` only calls `run`.** Everything the program takes from the operating system becomes an argument:

```go
func main() {
	if err := run(context.Background(), os.Args[1:], os.Getenv, os.Stdout); err != nil {
		fmt.Fprintf(os.Stderr, "orders: %v\n", err)
		os.Exit(1)
	}
}
```

The mechanism behind the split: `os.Exit` and `log.Fatal` end the process without running deferred calls, so a program that can exit from anywhere cannot close anything reliably. `run` returns an error instead, so every `defer` in it runs, and `main` is the only place that exits. The arguments make the program a function: a test calls `run` with its own arguments, a map for the environment and a buffer for output, in parallel with other tests, because nothing is read from the process. Ryer's own signature also takes stdin and stderr; take what your program uses.

**`run` builds dependencies with constructors, in dependency order**, and passes each to what needs it. Read it top to bottom and you have the service's dependency graph:

```go
func run(ctx context.Context, args []string, getenv func(string) string, stdout io.Writer) error {
	ctx, stop := signal.NotifyContext(ctx, os.Interrupt, syscall.SIGTERM)
	defer stop()

	cfg, err := loadConfig(args, getenv)
	if err != nil {
		return err
	}
	logger := slog.New(slog.NewJSONHandler(stdout, nil))

	db, err := sql.Open("pgx", cfg.databaseURL)
	if err != nil {
		return fmt.Errorf("open database: %w", err)
	}
	defer db.Close() // last: everything that uses it has stopped by then
	orders := NewPostgres(db)
```

`signal.NotifyContext` (Go 1.16) turns SIGINT and SIGTERM into a cancelled context; Ryer moved it from `main` into `run` after readers pointed out that, in `main`, its cancel function would never be called. The rest of `run`, starting the servers and stopping them, is the lifecycle section below.

**`NewServer` takes every dependency as an argument and returns an `http.Handler`.** The routes are listed in one place, so the service's whole API surface is one short function:

```go
// NewServer returns the service's HTTP handler. Every dependency is an
// argument; nothing is read from package state.
func NewServer(logger *slog.Logger, orders OrderStore) http.Handler {
	mux := http.NewServeMux()
	addRoutes(mux, logger, orders)
	return logRequests(logger, mux)
}

// addRoutes is the one place that lists the API.
func addRoutes(mux *http.ServeMux, logger *slog.Logger, orders OrderStore) {
	mux.Handle("POST /orders", handleCreateOrder(logger, orders))
	mux.Handle("GET /orders/{id}", handleGetOrder(logger, orders))
}
```

Returning `http.Handler` rather than a `*Server` struct means a test treats it like any handler, and middleware (lesson one's subject, [net/http done right](/learn/go/services-in-go/net-http-done-right)) wraps it without the caller knowing. A long parameter list is deliberate: Ryer's argument is type safety, since a call with a missing argument does not compile, while a struct of dependencies can be half filled in and still compile. When the list passes six or seven, this course reads it as a sign the service does too much, not as a reason to hide the list in a struct.

## Closures or methods

Each handler above is made by a function that receives exactly what it uses and returns the handler, which closes over it:

```go
func handleGetOrder(logger *slog.Logger, orders OrderStore) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		id, err := strconv.ParseInt(r.PathValue("id"), 10, 64)
		if err != nil {
			writeError(w, http.StatusNotFound, "no such order")
			return
		}
		o, err := orders.Get(r.Context(), id)
```

The common alternative is a struct holding every dependency, with handlers as methods:

```go
package httpapi

import (
	"context"
	"encoding/json"
	"log/slog"
	"net/http"
)

type Order struct {
	ID       string `json:"id"`
	Customer string `json:"customer"`
}

type OrderStore interface {
	Get(ctx context.Context, id string) (Order, error)
}

// Server holds every dependency; each handler is a method.
type Server struct {
	logger *slog.Logger
	orders OrderStore
	mux    *http.ServeMux
}

func NewServer(logger *slog.Logger, orders OrderStore) *Server {
	s := &Server{logger: logger, orders: orders, mux: http.NewServeMux()}
	s.mux.HandleFunc("GET /orders/{id}", s.getOrder)
	return s
}

func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) { s.mux.ServeHTTP(w, r) }

func (s *Server) getOrder(w http.ResponseWriter, r *http.Request) {
	o, err := s.orders.Get(r.Context(), r.PathValue("id"))
	if err != nil {
		s.logger.ErrorContext(r.Context(), "get order", "err", err)
		http.Error(w, "internal error", http.StatusInternalServerError)
		return
	}
	json.NewEncoder(w).Encode(o)
}
```

Both are dependency injection; neither touches package state. They differ in what a reader can see. A method can use any field of `Server`, so the struct's field list is the union of every handler's needs, and testing one handler means building the whole struct, or leaving fields nil and hoping that handler does not use them. A maker function's parameter list is that handler's needs and nothing else, and per-handler setup (a request type, a compiled template, a prepared value) happens once, outside the closure. Ryer moved from the struct to maker functions for that reason: no surprise dependencies when testing a single handler.

This course's position: maker functions by default for a service, because the struct grows with every feature and the functions do not. The struct reads better in a small server whose handlers all share the same two or three dependencies, and that is a fine place to stop. What reviewers reject is neither shape but the third: handlers that are plain functions reading package variables.

## The worked example, step by step

The restructuring of the 132-line file takes four steps, and the code compiles after each (each step is its own example file). The order matters: each step makes the next one possible without breaking anything.

**Step 1: `init` becomes `run`.** Everything `init` and `main` did moves into `run`, which returns errors instead of calling `Must`. The package variables are still there; only the place they are assigned has changed:

```go
// run does what init and main did, and reports failure instead of exiting.
func run(ctx context.Context, args []string, getenv func(string) string, stdout io.Writer) error {
	logger = slog.New(slog.NewJSONHandler(stdout, nil))
	addr = GetEnv(getenv, "ADDR", ":8080")
	var err error
	if expireAfter, err = time.ParseDuration(GetEnv(getenv, "EXPIRE_AFTER", "30m")); err != nil {
		return fmt.Errorf("EXPIRE_AFTER: %w", err)
	}
```

Already the import side effect is gone, a bad `EXPIRE_AFTER` is reported instead of silently becoming zero, and `db.Close` runs.

**Step 2: no package variables.** Each handler becomes a maker function taking the logger and the `*sql.DB`, `NewServer` builds its own mux, and `expirePending` takes a context and its dependencies:

```go
// NewServer returns the service's HTTP handler, with every route.
func NewServer(logger *slog.Logger, db *sql.DB) http.Handler {
	mux := http.NewServeMux()
	mux.Handle("POST /orders", handleCreateOrder(logger, db))
	mux.Handle("GET /orders/{id}", handleGetOrder(logger, db))
	return mux
}
```

The `var` block is deleted, and the compiler finds every use that was left. Handlers can now be constructed twice in one process with different dependencies, but they still run SQL, so testing one still needs a database.

**Step 3: the store moves out, behind interfaces its consumers define.** The SQL moves into a `Postgres` type in its own package, which returns domain values and translates `sql.ErrNoRows` into the domain's `ErrNotFound`:

```go
func (s *Postgres) Get(ctx context.Context, id int64) (Order, error) {
	var o Order
	err := s.db.QueryRowContext(ctx,
		`SELECT id, customer, cents, status, created FROM orders WHERE id = $1`, id).
		Scan(&o.ID, &o.Customer, &o.Cents, &o.Status, &o.Created)
	if errors.Is(err, sql.ErrNoRows) {
		return Order{}, ErrNotFound
	}
	if err != nil {
		return Order{}, fmt.Errorf("select order %d: %w", id, err)
	}
	return o, nil
}
```

and the handlers stop knowing it exists. They depend on the interface they declare, with the two methods they call:

```go
// OrderStore is what the handlers need from storage, and no more.
type OrderStore interface {
	Create(ctx context.Context, customer string, cents int) (Order, error)
	Get(ctx context.Context, id int64) (Order, error)
}
```

The expiry loop declares its own one-method `Expirer`. `*Postgres` satisfies both without mentioning either, because Go interfaces are satisfied implicitly.

**Step 4: every goroutine gets an owner.** `run` starts the servers and the expiry loop in an `errgroup` and stops them together, which the lifecycle section shows. The result is the "after" file: four internal packages and a `cmd`, with `main.go` at 126 lines including configuration and the admin handler.

## Interfaces at the seams, defined by the consumer

Go Code Review Comments, "Interfaces", states the rule: Go interfaces generally belong in the package that uses values of the interface type, not the package that implements them; the implementing package returns concrete types; and do not define interfaces before they are used. Google's style decisions, "Interfaces", say the consumer defines the interface with only the methods it uses, and warn against exporting test doubles of an interface solely for testing. [Methods and interfaces](/learn/go/the-go-way/methods-and-interfaces) covers why implicit satisfaction makes this possible: `store.Postgres` never names `httpapi.OrderStore`, so neither package imports the other for it.

The Python and Java habit is the opposite: the store package exports `type Store interface` with every method the store has, written "for mocking", next to the implementation. Three things go wrong with it. Every consumer depends on all 25 methods though it calls two, so a fake for the handler tests must implement 25. Adding a method to the store breaks every fake in the codebase. And the interface sits in the provider's package, so a consumer that wants to substitute something else must import the provider anyway.

Where the seams are in this service:

| Seam | Interface | Why it is there |
|---|---|---|
| Handlers to storage | `OrderStore` (2 methods), in `httpapi` | Handler tests run against a map, no database |
| Expiry loop to storage | `Expirer` (1 method), in `expiry` | The loop is tested with simulated time and a fake |
| `run` to the database | none: `*sql.DB` | `run` is the one place that knows what the concrete types are |
| Handlers to the logger | none: `*slog.Logger` | Its handler is already the seam; tests pass a logger writing to a buffer |

Not every dependency needs an interface. A concrete type is fine where no test or second implementation needs to substitute it; the interface is added when a consumer has a reason, by the consumer, and that is a three-line change. A test then passes a fake, a small hand-written type with a map inside (the `memoryOrders` of the tests below). The testing module's lesson on testing with dependencies argues for fakes over generated mocks.

## The dependency rule and the layout

The restructured service's packages:

```text
cmd/orders/main.go        main, run, loadConfig: the only code that knows every concrete type
internal/order/           Order, ErrNotFound: imports nothing of ours
internal/store/           Postgres: imports order and database/sql
internal/httpapi/         NewServer, handlers, OrderStore: imports order and net/http
internal/expiry/          Run, Expirer: imports order
```

Imports point inward. The domain package is at the centre and imports neither HTTP nor SQL; the adapters at the edges import the domain; only `main` imports everything, and it is the one place where concrete types meet. That is the dependency rule of [architecture and boundaries](/learn/senior-craft/software-craft/architecture-and-boundaries), and in Go the compiler enforces part of it: an import cycle is a build error, so a domain package that tries to import `httpapi` does not compile. The fixes for a cycle that does appear (move the shared type down, define an interface on the consuming side) are in [packages and naming](/learn/go/the-go-way/packages-and-naming).

The Go team's ["Organizing a Go module"](https://go.dev/doc/modules/layout), "Server project", recommends exactly this outline: commands in `cmd/`, the server's packages in `internal/`, because a server has nothing to export and `internal/` lets you refactor without breaking anyone. Name packages for what they provide (`store`, `httpapi`, `order`), never `utils`, `common` or `models`; and do not add a `pkg/` directory, which the page does not mention and which says nothing a reader needs.

## Lifecycle: who owns each goroutine

`run` owns every goroutine the service starts, and stops all of them before it returns. [errgroup and bounded parallelism](/learn/go/concurrency/errgroup-and-bounded-parallelism) supplies the tool: `errgroup.WithContext` returns a group and a context that is cancelled when any member returns an error, and `Wait` returns the first error after every member has returned.

```go
	ready.Store(true) // the listeners are bound; set before a failure can clear it
	g, ctx := errgroup.WithContext(ctx)
	g.Go(func() error { return serve(srv, ln) })
	g.Go(func() error { return serve(admin, adminLn) })
	g.Go(func() error { return RunExpiry(ctx, logger, orders, time.Minute, cfg.expireAfter) })
	g.Go(func() error {
		<-ctx.Done() // a signal, or one of the goroutines above failed
		ready.Store(false)
		logger.Info("shutting down", "drain_delay", cfg.drainDelay.String())
		time.Sleep(cfg.drainDelay) // let the load balancer see /readyz fail
		sctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), cfg.shutdownTimeout)
		defer cancel()
		return errors.Join(srv.Shutdown(sctx), admin.Shutdown(sctx))
	})
```

Trace a SIGTERM through it:

| Step | What happens | Why in this order |
|---|---|---|
| 1 | `NotifyContext` cancels `run`'s context; the group's context is its child, so it is cancelled too | One signal reaches every member |
| 2 | `RunExpiry` sees `ctx.Done()` and returns `nil` | A background loop stops at its next select |
| 3 | The fourth goroutine sets `ready` to false and waits `drainDelay` | The load balancer stops sending new requests before the listener closes |
| 4 | `Shutdown` on both servers: listeners close, in-flight requests finish, bounded by `shutdownTimeout` | Requests already accepted are completed, not dropped |
| 5 | Each `serve` returns `nil` (`ErrServerClosed` is not an error); `Wait` returns | Every goroutine has exited |
| 6 | `run` returns; the deferred `db.Close` runs, then `stop` | Reverse order of construction: the pool closes after everything that used it |

The shutdown context is built with `context.WithoutCancel(ctx)` (Go 1.21): deriving it from the cancelled `ctx` would hand `Shutdown` a context that is already done, and it would return at once without waiting for anything. The same group handles failure: if the admin listener's `Serve` fails, its error cancels the group's context, and the same steps run, with `Wait` returning that error. Run with `DRAIN_DELAY=2s` and stopped with SIGTERM:

```text
{"time":"2026-12-13T01:26:53.265925084-08:00","level":"INFO","msg":"serving","addr":"127.0.0.1:47471","admin_addr":"127.0.0.1:47472"}
{"time":"2026-12-13T01:26:54.256507772-08:00","level":"INFO","msg":"shutting down","drain_delay":"2s"}
{"time":"2026-12-13T01:26:56.262684087-08:00","level":"INFO","msg":"stopped","err":null}
```

[net/http done right](/learn/go/services-in-go/net-http-done-right) covers `Shutdown` and the server timeouts; [concurrency in production](/learn/go/concurrency/concurrency-in-production) covers graceful shutdown under load.

**Configuration and the logger are passed down, not looked up.** The handlers receive the logger; the store receives the pool; the expiry loop receives its interval. The context carries only what is scoped to one request: its deadline, its cancellation, a request or trace ID. [Context and cancellation](/learn/go/concurrency/context-and-cancellation) gives the rule, and Go Code Review Comments, "Contexts", adds: do not store a context in a struct. A logger or a store pulled out of `ctx.Value` is a dependency nobody can see in a signature.

## Testing the assembled service

Because `NewServer` takes its dependencies, an end-to-end test of the HTTP layer starts a real server on loopback with a fake store:

```go
func TestCreateThenGet(t *testing.T) {
	srv := httptest.NewServer(NewServer(slog.New(slog.DiscardHandler), &memoryOrders{orders: map[int64]Order{}}))
	defer srv.Close()

	resp, err := http.Post(srv.URL+"/orders", "application/json", strings.NewReader(`{"customer":"ana","cents":4200}`))
```

That exercises routing, decoding, status codes and middleware exactly as production does, with no database. Because `main` only calls `run`, the start-up and shutdown paths are testable too. A test runs `run` with a map for the environment and port 0, cancels its context, and checks that it returns:

```go
	ctx, cancel := context.WithCancel(context.Background())
	var out bytes.Buffer
	done := make(chan error, 1)
	go func() { done <- run(ctx, nil, func(k string) string { return env[k] }, &out) }()

	cancel()
	select {
	case err := <-done:
		if err != nil {
			t.Fatalf("run after cancel = %v; want nil", err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("run did not return within 5s of its context being cancelled")
	}
```

Both tests and a third (`run` with an empty environment returns an error naming `DATABASE_URL` without starting anything) pass in 0.05 seconds. Step 3's `run`, which blocks in `ListenAndServe` and never looks at its context, fails the second test after its full five seconds. Ryer goes further and runs every test through `run`, polling `/readyz` until the service is up; the testing module's lessons cover that, test databases, and the trade-offs.

## Frameworks: wire, fx and dig

| | `google/wire` | `uber-go/fx` | `uber-go/dig` |
|---|---|---|---|
| Mechanism | Code generation: you write providers and an injector that calls `wire.Build`; the tool writes the wiring as plain Go | Run time: constructors registered with `fx.Provide`, resolved by reflection when the app starts | Run time: the reflection-based container fx is built on |
| Errors in the graph | At generation time | At start-up | At start-up |
| Lifecycle | None: you write it | `fx.Lifecycle` hooks; `OnStop` hooks run in reverse order | None |
| Status | README: "This project is no longer maintained" | README: "the backbone of nearly all Go services at Uber" | README: good for powering a framework like fx, bad as a service locator in user code |

The no-framework majority's argument is that `run` already is the injector: constructors called in order, with the compiler checking every argument, readable by anyone who knows Go, and debuggable with a stack trace that has no reflection in it. A framework moves wiring errors from compile time to start-up (fx, dig) or adds a generation step (wire), and makes "where does this value come from?" a question about the framework.

Teams reconsider at scale, and the reason is reuse rather than size. When dozens of services assemble the same components (the logger, the tracer, the metrics registry, the database client, the RPC server, each with start and stop hooks), copying that wiring into every `run` is the cost, and an fx module per component is the cure. That is Uber's situation. A single service, even a large one, rarely is: a 300-line `run` is still a function you can read.

This course's position: wire services by hand. Choose fx when a platform team ships shared components to many services and their lifecycle hooks are the bulk of the wiring. Do not start a new project on wire, whose own README says it is unmaintained.

## What the community settled on, and where it still argues

Settled: dependencies wired by hand where the program starts, constructors that take what they use, interfaces declared by their consumers, no `init` wiring, `cmd/` and `internal/` for a server. Still argued:

- **Struct of handlers or maker functions.** Both inject; maker functions keep each handler's dependencies visible, the struct is shorter for small servers. Position above: maker functions by default.
- **`internal/` and layout.** The community agrees on `cmd/` and `internal/` for a server and disagrees about how finely to split `internal/`. Start with one package per concept that has its own dependencies (domain, storage, HTTP, each background job), and split further only when a package's imports start pulling in things half its files do not use.
- **Is `run` over-engineering for a small service?** It is about ten lines more than putting the same code in `main`, and it buys tests of start-up and shutdown, `defer`s that run, and parallel tests. This course uses it for anything that will be deployed; a throwaway tool can keep everything in `main`.

## When to break the rule

- **A command-line tool that runs and exits** can do its work in `main` with `log.Fatal`.
- **Logically constant package state** is fine: a sentinel error, a compiled regular expression, a lookup table. Google's best practices, "Global state", accept state that is logically constant.
- **`slog.SetDefault` and `otel.SetTracerProvider`** are the global registrations the previous lesson accepts, once, in `run`, for code you do not own.
- **An interface for a single implementation** is justified when the consumer needs a fake for tests, which is most storage and network seams; it is not justified "in case".

## How it fails in production

**Tests pass alone and fail together.** Symptom: `go test -run TestX` passes; the full suite fails intermittently, more often with `-shuffle=on` or `t.Parallel`. Diagnosis: two tests assign the package-level `store` or register on `http.DefaultServeMux` (the second registration panics with "conflicts with pattern"). Fix: `NewServer` with arguments; no package variables holding dependencies.

**Deploys cause a burst of 502s.** Symptom: every rollout shows a few seconds of errors at the load balancer. Diagnosis: on SIGTERM the process stops listening at once while the load balancer still routes to it; readiness never failed first, or the process exited without `Shutdown`. Fix: flip readiness, wait out the drain delay, then `Shutdown` with a timeout, in that order, as `run` does.

**"sql: database is closed" in the logs at every deploy.** Symptom: a burst of errors from the background job as the process stops. Diagnosis: the job was started with `context.Background()` and kept running after `run` had closed the pool. Fix: start it in the `errgroup` with the group's context, so `Wait` returns only after it has stopped, and close the pool after `Wait`.

**A store change breaks forty test files.** Symptom: adding a method to the store fails compilation in every package's mocks. Diagnosis: one exported 25-method interface next to the implementation, mocked everywhere. Fix: delete it; each consumer declares the two or three methods it calls.

## What a reviewer flags

- **A package-level variable holding a dependency** (`var db *sql.DB`). Fix: a constructor argument.
- **`init` that reads the environment, opens connections or registers handlers.** Fix: move it into `run`.
- **`log.Fatal` or `os.Exit` outside `main`.** Fix: return an error to `run`.
- **Routes registered in several files, or on `http.DefaultServeMux`.** Fix: one `addRoutes` on a mux `NewServer` creates.
- **An interface in the implementing package, or before a second use exists.** Fix: the consumer declares the methods it calls.
- **A `go` statement in `run` outside the group.** Fix: `g.Go`, with the group's context.
- **A shutdown context derived from the cancelled context.** Fix: `context.WithoutCancel`, then a timeout.
- **A logger or store fetched from `ctx.Value`.** Fix: a parameter.
- **A package named `utils`, `common` or `helpers`.** Fix: move each function next to its only caller, or into a package named for what it provides.

## Exercises

```exercise
id: no-package-state
title: "Make it idiomatic: a server built from its arguments"
prompt: |
  `NewServer` takes the logger and the store, and every test passes. But it
  does what the opening's service did: it copies its arguments into package
  variables, sets a default in `init`, and registers the handlers on
  `http.DefaultServeMux`, so the handlers read whatever was stored there last.
  The tests pass only because the grader runs each test in its own process;
  run them all in one process, as `go test` does on your machine, and the
  second `NewServer` panics because its patterns are already registered.

  Restructure it so that each call to `NewServer` builds an independent
  server: a mux of its own, and handlers that receive the logger and the store
  from `NewServer` (maker functions returning `http.Handler`, or methods on a
  struct that `NewServer` creates). Keep the behaviour, the exported names
  and the signature.

  Done when the tests still pass and the checks are quiet: no package-level
  variables other than the sentinel error, no `init`, and nothing registered
  on the default mux.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"encoding/json"
    	"errors"
    	"log/slog"
    	"net/http"
    )

    // Order is an order as the API returns it.
    type Order struct {
    	ID       string `json:"id"`
    	Customer string `json:"customer"`
    	Cents    int    `json:"cents"`
    }

    // ErrNotFound is what an OrderStore returns for an unknown ID.
    var ErrNotFound = errors.New("order not found")

    // OrderStore is what the handlers need from storage.
    type OrderStore interface {
    	Get(ctx context.Context, id string) (Order, error)
    	Create(ctx context.Context, customer string, cents int) (Order, error)
    }

    var (
    	store  OrderStore
    	logger *slog.Logger
    )

    func init() {
    	logger = slog.Default()
    }

    // NewServer returns the orders API.
    func NewServer(l *slog.Logger, s OrderStore) http.Handler {
    	logger = l
    	store = s
    	http.HandleFunc("GET /orders/{id}", getOrder)
    	http.HandleFunc("POST /orders", createOrder)
    	return http.DefaultServeMux
    }

    func getOrder(w http.ResponseWriter, r *http.Request) {
    	o, err := store.Get(r.Context(), r.PathValue("id"))
    	if errors.Is(err, ErrNotFound) {
    		writeJSON(w, http.StatusNotFound, map[string]string{"error": "no such order"})
    		return
    	}
    	if err != nil {
    		logger.ErrorContext(r.Context(), "get order", "err", err)
    		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal error"})
    		return
    	}
    	writeJSON(w, http.StatusOK, o)
    }

    func createOrder(w http.ResponseWriter, r *http.Request) {
    	var in struct {
    		Customer string `json:"customer"`
    		Cents    int    `json:"cents"`
    	}
    	if err := json.NewDecoder(r.Body).Decode(&in); err != nil || in.Customer == "" || in.Cents <= 0 {
    		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "want a customer and a positive amount"})
    		return
    	}
    	o, err := store.Create(r.Context(), in.Customer, in.Cents)
    	if err != nil {
    		logger.ErrorContext(r.Context(), "create order", "err", err)
    		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal error"})
    		return
    	}
    	writeJSON(w, http.StatusCreated, o)
    }

    func writeJSON(w http.ResponseWriter, status int, v any) {
    	w.Header().Set("Content-Type", "application/json")
    	w.WriteHeader(status)
    	json.NewEncoder(w).Encode(v)
    }
test_file:
  go: |
    package exercise_test

    import (
    	"bytes"
    	"context"
    	"encoding/json"
    	"errors"
    	"log/slog"
    	"net/http"
    	"net/http/httptest"
    	"strings"
    	"testing"

    	"exercise"
    )

    // fakeStore is an OrderStore backed by a map. If err is set, every call
    // fails with it.
    type fakeStore struct {
    	orders  map[string]exercise.Order
    	err     error
    	created int
    }

    func (f *fakeStore) Get(_ context.Context, id string) (exercise.Order, error) {
    	if f.err != nil {
    		return exercise.Order{}, f.err
    	}
    	o, ok := f.orders[id]
    	if !ok {
    		return exercise.Order{}, exercise.ErrNotFound
    	}
    	return o, nil
    }

    func (f *fakeStore) Create(_ context.Context, customer string, cents int) (exercise.Order, error) {
    	if f.err != nil {
    		return exercise.Order{}, f.err
    	}
    	f.created++
    	return exercise.Order{ID: "A-9", Customer: customer, Cents: cents}, nil
    }

    // serve builds a server around store, sends one request and returns the
    // response and everything the server logged.
    func serve(t *testing.T, store exercise.OrderStore, method, path, body string) (*httptest.ResponseRecorder, string) {
    	t.Helper()
    	var logs bytes.Buffer
    	srv := exercise.NewServer(slog.New(slog.NewJSONHandler(&logs, nil)), store)
    	rec := httptest.NewRecorder()
    	srv.ServeHTTP(rec, httptest.NewRequest(method, path, strings.NewReader(body)))
    	return rec, logs.String()
    }

    func TestGetReturnsTheOrder(t *testing.T) {
    	store := &fakeStore{orders: map[string]exercise.Order{"A-1": {ID: "A-1", Customer: "ana", Cents: 4200}}}
    	rec, _ := serve(t, store, "GET", "/orders/A-1", "")
    	var got exercise.Order
    	json.NewDecoder(rec.Body).Decode(&got)
    	if rec.Code != http.StatusOK || got.Customer != "ana" || got.Cents != 4200 {
    		t.Errorf("GET /orders/A-1 = %d %+v; want 200 and ana's order for 4200", rec.Code, got)
    	}
    }

    func TestGetUnknownOrderIs404(t *testing.T) {
    	rec, _ := serve(t, &fakeStore{orders: map[string]exercise.Order{}}, "GET", "/orders/A-404", "")
    	if rec.Code != http.StatusNotFound {
    		t.Errorf("GET /orders/A-404 = %d; want 404", rec.Code)
    	}
    }

    func TestStoreFailuresAreLoggedNotShown(t *testing.T) {
    	rec, logs := serve(t, &fakeStore{err: errors.New("connection reset by peer")}, "GET", "/orders/A-1", "")
    	if rec.Code != http.StatusInternalServerError {
    		t.Errorf("GET with a failing store = %d; want 500", rec.Code)
    	}
    	if strings.Contains(rec.Body.String(), "connection reset") {
    		t.Errorf("response body %q shows the internal error", rec.Body.String())
    	}
    	if !strings.Contains(logs, `"level":"ERROR"`) || !strings.Contains(logs, "connection reset by peer") {
    		t.Errorf("logs = %q; want an ERROR line with the store's error, written to the logger passed to NewServer", logs)
    	}
    }

    func TestCreateReturnsTheNewOrder(t *testing.T) {
    	store := &fakeStore{}
    	rec, _ := serve(t, store, "POST", "/orders", `{"customer":"bo","cents":900}`)
    	var got exercise.Order
    	json.NewDecoder(rec.Body).Decode(&got)
    	if rec.Code != http.StatusCreated || got.ID != "A-9" || got.Customer != "bo" {
    		t.Errorf("POST /orders = %d %+v; want 201 and the stored order", rec.Code, got)
    	}
    }

    func TestCreateRejectsAnOrderWithoutACustomer(t *testing.T) {
    	store := &fakeStore{}
    	rec, _ := serve(t, store, "POST", "/orders", `{"cents":900}`)
    	if rec.Code != http.StatusBadRequest || store.created != 0 {
    		t.Errorf("POST /orders without a customer = %d with %d orders created; want 400 and none", rec.Code, store.created)
    	}
    }
forbid:
  - pattern: '(?m)^var\s*\('
    message: "No package-level variables other than the sentinel error: the logger and the store arrive as NewServer's arguments."
  - pattern: '(?m)^var\s+\w+\s+[^=\s]'
    message: "No package-level variables other than the sentinel error: the logger and the store arrive as NewServer's arguments."
  - pattern: '(?m)^var\s+[a-z]\w*\s*='
    message: "No package-level variables other than the sentinel error: the logger and the store arrive as NewServer's arguments."
  - pattern: '\bfunc\s+init\s*\('
    message: "No init: whatever the server needs is set up by NewServer, where a caller can see it."
  - pattern: '\bhttp\.(Handle|HandleFunc)\(|\bDefaultServeMux\b'
    message: "Register routes on a mux that NewServer creates with http.NewServeMux, not on the global default mux."
hints:
  - "Start from the signature: `NewServer` already receives everything the handlers need. Where can it keep them so that two servers do not share them?"
  - "A function such as `handleGetOrder(logger *slog.Logger, store OrderStore) http.Handler` returns a closure over its arguments; `NewServer` registers one per route on `http.NewServeMux()`."
```

```exercise
id: run-until-cancelled
title: "Fix it: a Run that ignores its context"
prompt: |
  `Run` is the lifecycle part of a service's `run` function: it serves an
  HTTP server and runs a background worker. It ignores its context. Cancel
  it (SIGTERM, or a test's cleanup) and it keeps serving; the worker was
  started with `context.Background()` and never stops; and if either the
  server or the worker fails, the other carries on.

  Make `Run` own both and stop them together:

  - `ready` is true while serving. When `ctx` is cancelled, `Run` sets
    `ready` to false *before* calling `Shutdown`, so the load balancer stops
    sending requests first.
  - `Shutdown` gets a context that is not already cancelled and that expires
    after `shutdownTimeout`.
  - The worker gets a context that is cancelled when `Run` is stopping, and
    `Run` waits for it to return.
  - If the worker or `ListenAndServe` fails, the other is stopped too, and
    `Run` returns the first error. `http.ErrServerClosed` is not an error.
  - `Run` returns `nil` after a cancellation, and only once everything it
    started has returned.

  Done when the tests pass. They run in a `testing/synctest` bubble, so time
  is simulated and a goroutine left running fails the test.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    	"net/http"
    	"sync/atomic"
    	"time"
    )

    // Server is the part of *http.Server that Run uses.
    type Server interface {
    	ListenAndServe() error
    	Shutdown(ctx context.Context) error
    }

    // Run serves srv and runs worker (a background loop, such as expiring unpaid
    // orders) until ctx is cancelled, then shuts both down. ready is what the
    // readiness probe reports.
    func Run(ctx context.Context, srv Server, ready *atomic.Bool, worker func(context.Context) error, shutdownTimeout time.Duration) error {
    	go worker(context.Background())
    	ready.Store(true)
    	if err := srv.ListenAndServe(); err != nil && !errors.Is(err, http.ErrServerClosed) {
    		return err
    	}
    	return nil
    }
test_file:
  go: |
    package exercise_test

    import (
    	"context"
    	"errors"
    	"net/http"
    	"sync/atomic"
    	"testing"
    	"testing/synctest"
    	"time"

    	"exercise"
    )

    // Each test runs in a synctest bubble: time is simulated, and a goroutine
    // still blocked when the test ends fails it with a stack dump.

    // fakeServer serves until Shutdown is called, and records how Shutdown was
    // called. With failWith set, ListenAndServe fails at once, as it does when
    // the port is taken. With slowShutdown set, Shutdown waits until its
    // context gives up, like a server with a request that never finishes.
    type fakeServer struct {
    	ready        *atomic.Bool
    	failWith     error
    	slowShutdown bool

    	stopped         chan struct{}
    	shutdowns       atomic.Int32
    	readyAtShutdown atomic.Bool
    	ctxErrAtCall    error
    	timeout         time.Duration
    }

    func newFakeServer(ready *atomic.Bool) *fakeServer {
    	return &fakeServer{ready: ready, stopped: make(chan struct{})}
    }

    func (s *fakeServer) ListenAndServe() error {
    	if s.failWith != nil {
    		return s.failWith
    	}
    	<-s.stopped
    	return http.ErrServerClosed
    }

    func (s *fakeServer) Shutdown(ctx context.Context) error {
    	if s.shutdowns.Add(1) == 1 {
    		s.readyAtShutdown.Store(s.ready.Load())
    		s.ctxErrAtCall = ctx.Err()
    		if deadline, ok := ctx.Deadline(); ok {
    			s.timeout = time.Until(deadline)
    		}
    		close(s.stopped)
    	}
    	if s.slowShutdown {
    		<-ctx.Done()
    		return ctx.Err()
    	}
    	return nil
    }

    // worker is a background loop that runs until its context is cancelled, or
    // fails after failAfter if that is set. stopped reports that it returned.
    type worker struct {
    	failAfter time.Duration
    	stopped   atomic.Bool
    }

    var errWorker = errors.New("expire orders: database unreachable")

    func (w *worker) run(ctx context.Context) error {
    	defer w.stopped.Store(true)
    	var fail <-chan time.Time
    	if w.failAfter > 0 {
    		fail = time.After(w.failAfter)
    	}
    	select {
    	case <-ctx.Done():
    		return nil
    	case <-fail:
    		return errWorker
    	}
    }

    // start runs Run in a goroutine and returns the channel its result arrives on.
    func start(ctx context.Context, srv *fakeServer, ready *atomic.Bool, w *worker) <-chan error {
    	done := make(chan error, 1)
    	go func() { done <- exercise.Run(ctx, srv, ready, w.run, 5*time.Second) }()
    	return done
    }

    // result waits for Run to return, for up to a simulated minute.
    func result(t *testing.T, done <-chan error) error {
    	t.Helper()
    	select {
    	case err := <-done:
    		return err
    	case <-time.After(time.Minute):
    		t.Fatal("Run had not returned a minute later")
    		return nil
    	}
    }

    func TestReturnsNilOnceItsContextIsCancelled(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		ctx, cancel := context.WithCancel(context.Background())
    		var ready atomic.Bool
    		srv, w := newFakeServer(&ready), &worker{}
    		done := start(ctx, srv, &ready, w)
    		synctest.Wait()
    		if !ready.Load() {
    			t.Error("ready = false while serving; want true")
    		}
    		cancel()
    		if err := result(t, done); err != nil {
    			t.Errorf("Run after cancel = %v; want nil", err)
    		}
    		if srv.shutdowns.Load() == 0 {
    			t.Error("Run returned without calling Shutdown")
    		}
    	})
    }

    func TestStopsBeingReadyBeforeShuttingDown(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		ctx, cancel := context.WithCancel(context.Background())
    		var ready atomic.Bool
    		srv := newFakeServer(&ready)
    		done := start(ctx, srv, &ready, &worker{})
    		synctest.Wait()
    		cancel()
    		result(t, done)
    		if srv.readyAtShutdown.Load() {
    			t.Error("ready was still true when Shutdown was called; want false first, so the load balancer stops sending requests")
    		}
    	})
    }

    func TestShutsDownWithAFreshContextAndTheTimeout(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		ctx, cancel := context.WithCancel(context.Background())
    		var ready atomic.Bool
    		srv := newFakeServer(&ready)
    		done := start(ctx, srv, &ready, &worker{})
    		synctest.Wait()
    		cancel()
    		result(t, done)
    		if srv.ctxErrAtCall != nil {
    			t.Errorf("Shutdown's context was already done (%v) when Shutdown was called; want a context that is still live", srv.ctxErrAtCall)
    		}
    		if srv.timeout != 5*time.Second {
    			t.Errorf("Shutdown's context had %v left; want the 5s shutdown timeout", srv.timeout)
    		}
    	})
    }

    func TestWaitsForTheWorkerToStop(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		ctx, cancel := context.WithCancel(context.Background())
    		var ready atomic.Bool
    		w := &worker{}
    		done := start(ctx, newFakeServer(&ready), &ready, w)
    		synctest.Wait()
    		cancel()
    		result(t, done)
    		if !w.stopped.Load() {
    			t.Error("Run returned while the worker was still running; want it to stop the worker and wait for it")
    		}
    	})
    }

    func TestAFailingWorkerShutsTheServerDown(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		var ready atomic.Bool
    		srv := newFakeServer(&ready)
    		done := start(context.Background(), srv, &ready, &worker{failAfter: time.Second})
    		err := result(t, done)
    		if !errors.Is(err, errWorker) {
    			t.Errorf("Run = %v; want the worker's error", err)
    		}
    		if srv.shutdowns.Load() == 0 {
    			t.Error("the worker failed but the server was never shut down")
    		}
    	})
    }

    func TestAFailingServerStopsTheWorker(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		var ready atomic.Bool
    		srv := newFakeServer(&ready)
    		srv.failWith = errors.New("listen tcp :8080: bind: address already in use")
    		w := &worker{}
    		err := result(t, start(context.Background(), srv, &ready, w))
    		if !errors.Is(err, srv.failWith) {
    			t.Errorf("Run = %v; want the server's error", err)
    		}
    		if !w.stopped.Load() {
    			t.Error("Run returned while the worker was still running; want it stopped and waited for")
    		}
    	})
    }

    func TestShutdownGivesUpAfterTheTimeout(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		ctx, cancel := context.WithCancel(context.Background())
    		var ready atomic.Bool
    		srv := newFakeServer(&ready)
    		srv.slowShutdown = true
    		done := start(ctx, srv, &ready, &worker{})
    		synctest.Wait()
    		cancel()
    		begin := time.Now()
    		err := result(t, done)
    		if !errors.Is(err, context.DeadlineExceeded) {
    			t.Errorf("Run with a shutdown that never finishes = %v; want context.DeadlineExceeded", err)
    		}
    		if took := time.Since(begin); took != 5*time.Second {
    			t.Errorf("Run returned %v after cancel; want 5s, the shutdown timeout", took)
    		}
    	})
    }
hints:
  - "`errgroup.WithContext` (in `golang.org/x/sync/errgroup`) gives you a group whose context is cancelled when any member fails, and `Wait` returns the first error once all members have returned."
  - "Three members: one serves, one runs the worker with the group's context, one waits for that context to be done and then shuts the server down."
  - "A context derived from a cancelled context is already cancelled. `context.WithoutCancel(ctx)` keeps its values and drops its cancellation; add the timeout to that."
```

## Senior signals

- You keep `main` to one call of `run(ctx, args, getenv, ...)`, so start-up and shutdown are testable and every `defer` runs.
- You read `run` as the dependency graph: constructors in order, each value passed to what needs it, no package variables and no `init` wiring.
- You put routes in one function and give each handler only what it uses, and can say when a handler struct is the better shape.
- You let the consumer define a small interface at each seam that needs a fake, and keep concrete types everywhere else.
- You give every goroutine in a service an owner, run them in an `errgroup`, flip readiness before `Shutdown`, and close dependencies in reverse order.
- You can explain what wire, fx and dig do and why most Go services do without them, and you know the situation in which fx pays for itself.

## Check yourself

```quiz
- q: |-
    What does this program print?

    ```go
    var settings map[string]string

    func NewServer(s map[string]string) http.Handler {
    	settings = s
    	mux := http.NewServeMux()
    	mux.HandleFunc("GET /region", func(w http.ResponseWriter, r *http.Request) {
    		fmt.Fprint(w, settings["region"])
    	})
    	return mux
    }

    func main() {
    	eu := NewServer(map[string]string{"region": "eu"})
    	us := NewServer(map[string]string{"region": "us"})
    	_ = us

    	rec := httptest.NewRecorder()
    	eu.ServeHTTP(rec, httptest.NewRequest("GET", "/region", nil))
    	fmt.Println(rec.Body.String())
    }
    ```
  options: ["Nothing: it panics on a duplicate pattern", "`eu`, because each mux has its own handler", "An empty line, because `settings` was reset", "`us`, because both handlers read one variable"]
  answer: 3
  explanation: >-
    Each call makes its own mux, so there is no duplicate registration, but both closures read the package variable settings, and the second call overwrote it. Two servers in one process (a test suite, two tenants) silently share whatever was assigned last. Passing s into the handler, so the closure captures the argument rather than a global, gives each server its own.
- q: |-
    What does this print?

    ```go
    g, ctx := errgroup.WithContext(context.Background())
    g.Go(func() error {
    	<-ctx.Done()
    	fmt.Println("server: shutting down")
    	return nil
    })
    g.Go(func() error {
    	return errors.New("expiry: database unreachable")
    })
    fmt.Println("run returned:", g.Wait())
    ```
  options: ["Only the `run returned:` line, with the worker's error", "Only `run returned: <nil>`, as the first member returned nil", "`server: shutting down`, then the worker's error", "Nothing: Wait blocks forever on the server's ctx.Done"]
  answer: 2
  explanation: >-
    The failing member's error cancels the group's context, which releases the first member, and Wait returns the first non-nil error once both have returned. That is how one failure in run stops the server and the background jobs together. Wait never returns before every member has finished.
- q: >-
    Package billing has an init function that reads DATABASE_URL and calls log.Fatal if it is empty. Package invoices imports billing to use one of its types. What happens when you run go test in invoices on a machine without DATABASE_URL?
  options: ["The tests run, and only those that touch billing's database fail", "Nothing: init runs only for the main package of a program", "The test binary exits before any test runs, and skips deferred calls", "go vet reports the init function and the build stops"]
  answer: 2
  explanation: >-
    Every imported package is initialised before main, and a test binary is a program whose main runs the tests, so billing's init runs first and log.Fatal ends the process before any test, without running deferred calls. Package initialisation is not lazy and is not limited to the main package. Constructors called from run make the dependency explicit and the failure an error.
- q: >-
    A store package exports `type Store interface` with 25 methods, next to its Postgres implementation, and every handler package accepts a Store. What does a reviewer ask for?
  options: ["Each consumer declares an interface with only the methods it calls", "Accept *store.Postgres everywhere and drop the interface entirely", "Split Store into five interfaces of five methods in the store package", "Generate a mock of Store so the tests can stop writing fakes"]
  answer: 0
  explanation: >-
    Go interfaces are satisfied implicitly, so the consumer can declare the two methods it uses and the concrete type satisfies it without naming it; fakes shrink to two methods and new store methods break nothing. Splitting inside the provider still guesses at consumers' needs, dropping interfaces loses the fake for tests, and a generated mock keeps the 25-method coupling.
- q: >-
    In run, the shutdown goroutine does `sctx, cancel := context.WithTimeout(ctx, 20*time.Second)` and calls `srv.Shutdown(sctx)`, where ctx is the errgroup's context that a SIGTERM has just cancelled. What happens to in-flight requests?
  options: ["They are retried on another replica by the http.Server", "They finish in full, because Shutdown ignores its context", "They get up to 20 seconds, the timeout given to Shutdown", "They are cut off, because Shutdown's context is already done"]
  answer: 3
  explanation: >-
    A context derived from a cancelled parent is cancelled at once, whatever timeout is added, so Shutdown returns the context's error at once, run returns, and the process exits with those requests still running. Build the shutdown context from context.WithoutCancel(ctx) or context.Background(), then add the timeout. Shutdown does honour its context, and the server never retries requests elsewhere.
```
