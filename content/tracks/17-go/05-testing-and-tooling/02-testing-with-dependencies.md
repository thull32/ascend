---
slug: testing-with-dependencies
title: "Testing with dependencies: seams, fakes, httptest, simulated time and a real Postgres"
description: Why Go code cannot be patched at run time and how designs provide the seams instead; stubs, fakes, spies and mocks, and why Go prefers hand-written fakes; httptest for handlers and clients, including Go 1.27's in-memory test server; time under test with an injected clock or testing/synctest; integration tests against a real Postgres; fstest.MapFS; and the causes of flaky Go tests.
minutes: 55
difficulty: medium
tags: [go, golang, testing, fakes, mocks, httptest, synctest, testcontainers, postgres, flaky-tests]
---
A Python service renews subscriptions. Its test replaces the clock and the payment provider for the duration of one test, because `unittest.mock.patch` can replace any attribute of any module at run time:

```python
@patch("billing.renewals.datetime")
@patch("billing.renewals.stripe.Charge.create")
def test_renews_a_due_subscription(charge, dt):
    dt.now.return_value = datetime(2026, 3, 1)
    renew(Subscription(customer="cus_1", cents=900, renews_at=datetime(2026, 3, 1)))
    charge.assert_called_once_with(customer="cus_1", amount=900)
```

Go has no `patch`. A function call is resolved at compile time, a package's functions cannot be reassigned, and there is no attribute lookup to intercept. The first workaround a Python engineer finds is to make the seam a package-level variable and swap it in the test:

```go
// Package-level seams, swapped by tests the way mock.patch swaps attributes.
var (
	now    = time.Now
	charge = chargeCard // calls the payment provider over the network
)
```

```go
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			now = func() time.Time { return tc.today }
			var charged bool
			charge = func(context.Context, string, int64) error { charged = true; return nil }
			if err := Renew(t.Context(), &Subscription{RenewsAt: due}); err != nil {
				t.Fatal(err)
			}
			if charged != tc.charged {
				t.Errorf("Renew on %s: charged = %t, want %t", tc.today.Format(time.DateOnly), charged, tc.charged)
			}
		})
```

It passes. On this lesson's machine (Go 1.27.5, a 32-thread Ryzen 9 9950X3D under WSL2), `go test -count=200` run five times passed all 1,000 runs, because each subtest finishes in microseconds and the two rarely overlap. Under the race detector, `go test -race -count=50` run six times reported the race in four of them:

```text
WARNING: DATA RACE
Write at 0x00000080fab0 by goroutine 39:
  billing.TestRenew.func1()
      /…/habit_test.go:50 +0x10f

Previous write at 0x00000080fab0 by goroutine 40:
  billing.TestRenew.func1()
      /…/habit_test.go:50 +0x10f
(stacks of the creating goroutines cut)
    --- FAIL: TestRenew/due (0.00s)
        testing.go:1867: race detected during execution of test
```

Two parallel subtests wrote the same global. That is the habit's cost in one picture: the dependency is invisible in `Renew`'s signature, every test that swaps it is serial or racy, and a test that forgets to restore it breaks the next one. The review comment is that the design has no seam, and that a seam is something the code offers, not something a test forces open.

This lesson is about where Go code puts its seams, what to put behind them in a test, and when to use the real thing instead. It continues from [Table-driven tests](/learn/go/testing-and-tooling/table-driven-tests); which level to test at in general is [Testing strategy](/learn/senior-craft/software-craft/testing-strategy)'s subject.

## Seams the design provides

The idiom makes every dependency a value the caller passes in. `Renewer` needs a store, a payment provider and a clock, and says so:

```go
// Charger is what Renewer needs from a payment provider: defined here, by
// the consumer, with the one method it calls.
type Charger interface {
	Charge(ctx context.Context, customer string, cents int64) (chargeID string, err error)
}

// Store is what Renewer needs from storage.
type Store interface {
	ListDue(ctx context.Context, at time.Time) ([]Subscription, error)
	Get(ctx context.Context, id string) (Subscription, error)
	Save(ctx context.Context, s Subscription) error
}

// Renewer charges every subscription that is due and moves it on a month.
// Its dependencies are fields, set by main and by tests.
type Renewer struct {
	Store    Store
	Payments Charger
	Now      func() time.Time
}
```

Three kinds of seam are at work, and each has a rule.

**A small interface, defined by the consumer.** `Charger` lives in the billing package, next to `Renewer`, and lists the one method `Renewer` calls, not the forty methods of the provider's SDK. Any type with that method satisfies it, without declaring so: the real HTTP client, the test's fake, a decorator that adds retries. Go Code Review Comments, "Interfaces", states the rule: interfaces generally belong in the package that uses values of the interface type, and "Do not define interfaces on the implementor side of an API “for mocking”; instead, design the API so that it can be tested using the public API of the real implementation." [Methods and interfaces](/learn/go/the-go-way/methods-and-interfaces) covers why implicit satisfaction makes this cheap.

**A function value for a single operation.** `Now func() time.Time` is the smallest possible seam: production sets `time.Now`, a test sets a closure returning a fixed instant. Use a function when the dependency is one operation; an interface with one method buys nothing over it except a name.

**Fields set by `main`.** The wiring happens once, where the program starts: `main` (or a `run` function) builds the real store, the real client and `time.Now`, and hands them to `Renewer`. [Structure and dependency injection](/learn/go/services-in-go/structure-and-dependency-injection) covers that shape; it is why Go services rarely need a dependency-injection framework.

**What not to abstract.** A seam is a cost: an indirection a reader must follow and an interface that must be kept in step. Do not put pure computation behind one (call the real `ParseRange`); do not wrap value types or the standard library's in-process machinery (a `bytes.Buffer`, an `http.Handler`, an `fs.FS` that can be in memory); and do not wrap a dependency you can run for real in milliseconds. Put seams where the real thing is slow, non-deterministic, expensive or outside your control: the network, the clock, randomness, a third-party API.

## Test doubles, by name

The vocabulary comes from Gerard Meszaros, popularised by Martin Fowler's essay ["Mocks Aren't Stubs"](https://martinfowler.com/articles/mocksArentStubs.html) (2007):

| Double | What it is | In Go, typically |
|---|---|---|
| Stub | Canned answers to the calls the test makes | A struct whose method returns a field |
| Fake | A working implementation that takes a shortcut | A map behind a mutex implementing `Store`; an in-memory HTTP API |
| Spy | A stub that also records how it was called | A fake with a `charged []string` field the test reads |
| Mock | Pre-programmed with expectations about calls, and fails the test when they are not met | Generated by `gomock` or `mockery` |

The Go community's habit is the fake. Here is the one `Renewer`'s test uses, and the test, which asserts on outcomes (who was charged, what the store now holds) rather than on the calls that produced them:

```go
func TestRenewDue(t *testing.T) {
	jan := time.Date(2026, 1, 15, 0, 0, 0, 0, time.UTC)
	store := newMemStore(
		Subscription{ID: "sub-1", Customer: "cus-1", Cents: 900, RenewsAt: jan},
		Subscription{ID: "sub-2", Customer: "cus-2", Cents: 900, RenewsAt: jan.AddDate(0, 0, 10)},
	)
	payments := &fakeCharger{}
	r := &Renewer{Store: store, Payments: payments, Now: func() time.Time { return jan }}

	n, err := r.RenewDue(t.Context())
	if err != nil || n != 1 {
		t.Fatalf("RenewDue() = %d, %v; want 1, nil", n, err)
	}
	if want := []string{"cus-1:900"}; !slices.Equal(payments.charged, want) {
		t.Errorf("charged %v, want %v", payments.charged, want)
	}
	got, err := store.Get(t.Context(), "sub-1")
	if err != nil {
		t.Fatal(err)
	}
	if want := jan.AddDate(0, 1, 0); !got.RenewsAt.Equal(want) {
		t.Errorf("sub-1 renews at %v, want %v", got.RenewsAt, want)
	}
}
```

`memStore` is about forty lines: a map, a mutex, `ListDue` filtering and sorting, `Get` returning a wrapped `ErrNotFound`. It is written once, next to the interface, and every test of every consumer of `Store` uses it. Google's best practices, "Test double and helper packages", give it a home when other packages need it: a package named after the original with `test` appended (`creditcardtest`), and short type names: `Stub`, which they call "strictly preferable" to `StubService` or "the very poor" `StubCreditCardService`, or names for behaviour such as `AlwaysCharges` and `AlwaysDeclines` when there are several.

## Fakes over mocks: the over-specified test

A mock checks the conversation instead of the result. The same test written with a mock (a hand-written one here, the shape `gomock` and `mockery` generate) scripts the calls it expects:

```go
func TestRenewDueWithMock(t *testing.T) {
	jan := time.Date(2026, 1, 15, 0, 0, 0, 0, time.UTC)
	due := []Subscription{{ID: "sub-1", Customer: "cus-1", Cents: 900, RenewsAt: jan}}
	store := newMockStore(t, due, "ListDue", "Save sub-1")
	r := &Renewer{Store: store, Payments: &fakeCharger{}, Now: func() time.Time { return jan }}

	if n, err := r.RenewDue(t.Context()); err != nil || n != 1 {
		t.Fatalf("RenewDue() = %d, %v; want 1, nil", n, err)
	}
}
```

Both tests pass. Then a production incident: two replicas ran `RenewDue` at once and charged a customer twice. The fix re-reads each subscription before charging it, so a replica skips one another has just renewed:

```go
	for _, s := range due {
		// Another replica may have renewed it since ListDue: read it again.
		cur, err := r.Store.Get(ctx, s.ID)
		if err != nil {
			return renewed, fmt.Errorf("renew %s: %w", s.ID, err)
		}
		if cur.RenewsAt.After(r.Now()) {
			continue
		}
		s = cur
```

For the case both tests describe, the behaviour is unchanged: the same customer charged once, the same subscription moved on a month. The fake-based test passes. The mock-based one fails:

```text
--- FAIL: TestRenewDueWithMock (0.00s)
    renew_test.go:190: unexpected call Get sub-1; expected [Save sub-1]
    renew_test.go:170: missing calls: [Save sub-1]
FAIL
```

That is the over-specified test: it encoded how `RenewDue` talks to its store, so a correct change to the how fails it, and the person making the change learns nothing except that the script needs rewriting. Across a codebase, every such test is rewritten with every refactor, and rewriting expectations until they pass is how a mock suite stops protecting anything. Fowler's essay names the trade-off: mockist tests are "more coupled to the implementation of a method". The fake is also the better test of the fix: give `memStore` a subscription that another "replica" renews between `ListDue` and `Get`, and assert that nobody is charged.

**What `gomock` and `mockery` are.** `gomock` generates mock implementations of an interface from its definition (`mockgen`) with an expectation API (`EXPECT().Get(gomock.Any(), "sub-1").Return(…)`); the original `github.com/golang/mock` was archived in June 2023 and its README points to the fork Uber maintains, [`go.uber.org/mock`](https://pkg.go.dev/go.uber.org/mock/gomock). `mockery` generates mocks for interfaces "using the stretchr/testify/mock package". Teams still use them, for good reasons, in three places: when the interaction is the behaviour (an audit record must be written exactly once; a charge must not be attempted after a decline); when the interface belongs to a third party and is too large to fake by hand; and in codebases built around them, where consistency is worth more than purity. Outside those, prefer a fake, and when you need to assert on a call, make the fake a spy and check what it recorded.

## HTTP: handlers, clients and real transports

**Handlers are tested in process.** An `http.Handler` is a method call: build a request with `httptest.NewRequest`, a `httptest.NewRecorder` as the `ResponseWriter`, call `ServeHTTP` (on your `ServeMux`, so the routing is tested too), and read `rec.Result()`. No listener, no port, microseconds per case, and it works in the exercise sandbox. Handlers themselves are the subject of [net/http done right](/learn/go/services-in-go/net-http-done-right).

**Clients are tested against a real server.** A client that calls a payment provider is configured, not hard-wired: it takes a base URL and an `*http.Client`, because that is where timeouts, TLS and test servers come from.

```go
// Client calls the payment provider's HTTP API.
type Client struct {
	BaseURL string       // "https://api.payments.example" in production
	HTTP    *http.Client // injected: timeouts, TLS and test servers come from here
}
```

The test runs it against a fake of the provider's API: an `http.Handler` implementing the one endpoint in memory, with the provider's validation and its failure modes (a decline is a `402`):

```go
func (f *fakeAPI) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost || r.URL.Path != "/v1/charges" {
		http.NotFound(w, r)
		return
	}
	if r.Header.Get("Content-Type") != "application/json" {
		http.Error(w, "want application/json", http.StatusUnsupportedMediaType)
		return
	}
```

Three servers can host it. `httptest.NewServer(h)` listens on a loopback port and `srv.URL` is its address; `httptest.NewTLSServer(h)` does the same over TLS, and `srv.Client()` trusts its certificate. Go 1.27 added a third, and the documentation now says most tests should use it: `httptest.NewTestServer(t, h)` runs the server on an in-memory network, registers its own shutdown with `t.Cleanup`, and returns a client that sends every request to it, whatever the host name, over HTTP or HTTPS. No port is opened, so there is no port to exhaust or collide on, and it works in the exercise sandbox and inside a `synctest` bubble:

```go
func TestChargeInMemory(t *testing.T) {
	srv := httptest.NewTestServer(t, &fakeAPI{})
	c := &Client{BaseURL: "https://api.payments.example", HTTP: srv.Client()}

	id, err := c.Charge(t.Context(), "cus-1", 900)
	if err != nil || id != "ch_1" {
		t.Fatalf("Charge(%q, 900) = %q, %v; want %q, nil", "cus-1", id, err, "ch_1")
	}
}
```

The tempting shortcut is to fake one level lower: an `http.RoundTripper` that returns a canned response, set as the client's `Transport`. It is fast and needs no handler, and it tests much less. A version of the client that forgets to set `Content-Type` passes a canned-transport test and fails against the fake API:

```go
	canned := roundTripFunc(func(r *http.Request) (*http.Response, error) {
		return &http.Response{
			StatusCode: http.StatusCreated,
			Header:     http.Header{"Content-Type": {"application/json"}},
			Body:       io.NopCloser(strings.NewReader(`{"id":"ch_1"}`)),
		}, nil
	})
```

```text
=== RUN   TestChargeWithCannedTransport
--- PASS: TestChargeWithCannedTransport (0.00s)
=== RUN   TestChargeAgainstFakeAPI
    rt_test.go:115: Charge("cus-1", 900) = "", charge cus-1: 415 Unsupported Media Type; want "ch_1", nil
--- FAIL: TestChargeAgainstFakeAPI (0.00s)
```

The canned transport never looked at the request, so it could not object to it. Every check you add to it re-implements a server, badly, and it still skips the parts of `net/http` you depend on: request serialisation, redirects, connection reuse, body handling, timeouts. Google's best practices, "Use real transports", make this the rule: prefer the real client connected to a test version of the backend, rather than hand-implementing the client, "due to the complexity of imitating client behavior correctly". Keep `RoundTripper` fakes for what only a transport can do: injecting a connection error, or a test of a `RoundTripper` you wrote.

## Time under test

Time is a dependency like any other, and there are two ways to control it.

**An injected clock.** `Now func() time.Time` in `Renewer` makes "today" an input. This is the right tool when time is data: whether a token has expired at a given instant, which billing period a date falls in, how a report renders in a time zone. The test states the instant, and nothing waits.

**`testing/synctest`.** For code that waits (timeouts, tickers, retries with backoff, goroutines that coordinate through channels), an injected clock is not enough: you would also need injectable timers and tickers, and every library in between would have to accept them. Since Go 1.25, `synctest.Test(t, f)` runs `f` in a bubble where the `time` package itself uses a fake clock, starting at midnight UTC on 1 January 2000, that advances only when every goroutine in the bubble is durably blocked. The client's timeout, tested with a provider that takes a minute to answer:

```go
func TestChargeGivesUpAtTheClientTimeout(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		srv := httptest.NewTestServer(t, &fakeAPI{delay: time.Minute})
		hc := srv.Client()
		hc.Timeout = 5 * time.Second
		c := &Client{BaseURL: "https://api.payments.example", HTTP: hc}

		start := time.Now()
		_, err := c.Charge(t.Context(), "cus-1", 900)
		if took := time.Since(start); err == nil || took != 5*time.Second {
			t.Errorf("Charge against a stalled provider: err = %v after %v; want an error after 5s", err, took)
		}
		t.Logf("%v after %v", err, time.Since(start))
	})
}
```

```text
=== RUN   TestChargeGivesUpAtTheClientTimeout
    payments_test.go:131: charge cus-1: Post "https://api.payments.example/v1/charges": context deadline exceeded after 5s
--- PASS: TestChargeGivesUpAtTheClientTimeout (0.00s)
```

Exactly 5 seconds of simulated time, under a millisecond of real time, and the same result on every run. Nothing in the client changed to make that possible: no clock interface, no timer factory. That is why this course treats `synctest` as the standard answer for code that waits, and keeps the injected clock for time as data. Third-party clock packages that fake timers through an interface predate `synctest`; prefer the standard library in new code.

The rules come from the package documentation, and each one is a way a test goes wrong:

- **Durably blocked means blocked on something inside the bubble**: a channel created in the bubble, a `select` whose cases are all such channels, `sync.Cond.Wait`, a `WaitGroup` used in the bubble, `time.Sleep`. A goroutine waiting to lock a `sync.Mutex`, in a system call or on real network I/O is not durably blocked, so time cannot advance past it. A test where the bubble's root holds a mutex that another goroutine wants and calls `synctest.Wait` never returns: it ended with `panic: test timed out after 5s` when run with `-timeout 5s`.
- **Channels, timers and tickers belong to the bubble that created them.** One created outside, in a package-level variable or a shared fixture, is not part of the bubble, and operating on a bubbled one from outside panics. Create the system under test inside the bubble.
- **Use `synctest.Wait` to observe a settled state** before asserting on what goroutines did; Go 1.27's `synctest.Sleep(d)` is `time.Sleep(d)` followed by `synctest.Wait()`, for the common case where the test and the code under test sleep for the same time.

**Time stops when the bubble's root function returns.** A goroutine still waiting for time to pass is then stuck, and `Test` reports it, with its stack and where it was created:

```go
		go func() {
			tick := time.NewTicker(time.Second)
			defer tick.Stop()
			for {
				select {
				case <-tick.C:
				case <-stop:
					return
				}
			}
		}()
		time.Sleep(3 * time.Second)
		// missing: close(stop)
```

```text
--- FAIL: TestForgetsToStopTheTicker (0.00s)
panic: deadlock: main bubble goroutine has exited but blocked goroutines remain [recovered, repanicked]

goroutine 10 [select (durable), synctest bubble 1]:
pitfalls.TestForgetsToStopTheTicker.func1.1()
	/…/pitfalls_test.go:18 +0xa9
(the panicking goroutine's stack and the rest of this one's cut)
```

That is a goroutine-leak detector for free, which [Goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes) relies on throughout the concurrency module.

## Databases and other real dependencies

A mocked `*sql.DB` checks that your code sent the SQL string you expected, which is what you already believed. It cannot tell you that the query is wrong, that the unique index turns a duplicate into error `23505`, that a migration and the code disagree about a column, or that two transactions deadlock. Only the real database can, so Go teams test their storage layer against it: a real Postgres, started for the test run.

Two ways to get one. A **shared instance**, started once (a local container, or a service container in CI), with each test run creating its own database. Or **`testcontainers-go`**, which starts a container from the test itself through the Docker API: its Postgres module's `Run(ctx, "postgres:17-alpine", …)` starts the image, waits with `BasicWaitStrategies()` (which, per its documentation, waits for the ready message twice because Postgres restarts once during first start-up, then for the port), and `ConnectionString` returns the address; it also offers `Snapshot` and `Restore` of a template database. The pattern below supports both: it uses `TEST_DATABASE_URL` when it is set and starts a container otherwise, migrates once in `TestMain`, and skips integration tests under `-short`.

```go
func TestMain(m *testing.M) {
	flag.Parse()
	if testing.Short() {
		m.Run() // integration tests skip themselves
		return
	}
	ctx := context.Background()
	url := os.Getenv("TEST_DATABASE_URL") // a shared local instance or a CI service
	if url == "" {
		pg, err := postgres.Run(ctx, "postgres:17-alpine",
			postgres.WithDatabase("app"),
			postgres.WithPassword("test"),
			postgres.BasicWaitStrategies(),
		)
		if err != nil {
			log.Fatalf("starting Postgres: %v", err)
		}
		defer testcontainers.TerminateContainer(pg)
		if url, err = pg.ConnectionString(ctx, "sslmode=disable"); err != nil {
			log.Fatal(err)
		}
	}
```

Each test then gets isolation. The cheapest is a transaction rolled back at the end, which works when the store accepts anything with `Exec` and `QueryRow` (`*pgxpool.Pool` and `pgx.Tx` both do; `sqlc` generates a `DBTX` interface for the same reason):

```go
// testTx returns a transaction that is rolled back when the test ends, so
// each test sees the migrated schema and none of the other tests' rows.
func testTx(t *testing.T) pgx.Tx {
	t.Helper()
	if testing.Short() {
		t.Skip("integration test: needs Postgres")
	}
	tx, err := testDB.Begin(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	// t.Context() is already cancelled when cleanups run.
	t.Cleanup(func() { tx.Rollback(context.Background()) })
	return tx
}
```

What each strategy costs, measured here against Postgres 17.11 in Docker 29.8.1 on 127.0.0.1 with pgx 5.13.0: each figure is the mean of a loop (500, 100 and 20 iterations) that sets up and tears down one test's isolation, the first two including a test's worth of work (two inserts), and the range is over three fresh containers:

| Isolation per test | Mean cost | Limits |
|---|---|---|
| Transaction rolled back | 2.7 to 3.1 ms | Code that commits or opens its own transactions cannot run inside it |
| `TRUNCATE` of the tables touched | 8.7 to 9.2 ms | Tests in one database cannot run in parallel |
| `CREATE DATABASE … TEMPLATE` a migrated template | 115 to 144 ms | None for isolation; the slowest |
| Container start (`docker run` to accepting connections) | 2.3 s; 4.5 s on the first of three runs | Once per package, not per test |

Use transactions by default, a database per test when the code manages its own transactions, and one container per package run, never per test. Name the trade-offs: a test inside a rolled-back transaction never sees what happens on commit (deferred constraints, triggers that fire at commit), and parallel tests in separate transactions still contend for the same unique keys, because a second insert of a key that an uncommitted transaction holds waits for that transaction to end. Give each test its own keys, and seed shared reference data once, in the template or in `TestMain`.

Keep slow tests out of the inner loop: `testing.Short()` in the test (run `go test -short ./...` while editing and the full suite in CI), or a build tag such as `//go:build integration` on the file, which `go test` skips unless run with `-tags integration`. `-short` keeps the code compiling in every run; a build tag lets it rot unnoticed until CI builds it, so prefer `-short` unless the tests need dependencies the default build cannot have.

## File systems: `io/fs` is the seam

The standard library already defines the interface: a function that reads files takes an `fs.FS`. Production passes `os.DirFS("/etc/billing")` or an `embed.FS`; a test passes `fstest.MapFS`, a map from path to contents:

```go
func TestLoadPlans(t *testing.T) {
	fsys := fstest.MapFS{
		"plans/basic.json": {Data: []byte(`{"name": "basic", "cents": 900}`)},
		"plans/pro.json":   {Data: []byte(`{"name": "pro", "cents": 2900}`)},
		"plans/README.md":  {Data: []byte("not a plan")},
	}
```

That runs in memory, in parallel, and in the exercise sandbox. When the code must write real files, `t.TempDir()` gives each test its own directory, removed afterwards. `fstest.TestFS` checks that an `fs.FS` you implemented yourself behaves like one.

## Flaky tests in Go, and their usual causes

A test that fails sometimes is a bug in the test or in the code, and in Go it is usually one of five:

- **Real time.** `time.Sleep(100 * time.Millisecond)` and then an assertion that a goroutine has finished, or an elapsed-time bound, fails on a loaded CI runner. Fix: `synctest`, or synchronise on an event (a channel, a `WaitGroup`) instead of a duration.
- **Ports.** A fixed port collides with another test or process. Fix: `httptest.NewTestServer`, or `NewServer`, whose loopback port the kernel chooses.
- **Shared global state.** Package variables swapped by tests, a default `http.Client` or logger reconfigured, an environment variable. Fix: pass dependencies in; `t.Setenv` panics in parallel tests precisely because the environment is global.
- **Map iteration order.** Go randomises it on purpose, so a test that compares a slice built from a map passes until it does not. In this lesson's second exercise, a store that lists users straight from its map passed the ordering test in 3 of 20 runs. Fix: sort, or compare with `cmpopts.SortSlices`.
- **Goroutine leaks and unsynchronised writes.** A goroutine from one test still running in the next, or two goroutines writing one variable, as in the opening. Fix: owned goroutines with a way to stop, and `go test -race ./...` in every CI run; the race detector is covered in [Sharing memory safely](/learn/go/concurrency/sharing-memory-safely).

To reproduce one: `go test -run 'TestName$' -count=500` hammers it, `-race` finds the unsynchronised access, and `-shuffle=on` with the printed seed finds order dependence. The same flake-triage discipline for any language is in [Testing strategy](/learn/senior-craft/software-craft/testing-strategy).

## End to end, through `run`

The services module builds programs around a testable `run` function, with `main` reduced to calling it; a signature such as `func run(ctx context.Context, args []string, getenv func(string) string, stdout io.Writer) error` makes it a seam for the whole service: a test can start it with its own arguments and environment (a `TEST_DATABASE_URL`, a fake provider's URL from `httptest.NewServer`, port `0`), in a goroutine, wait for it to report readiness, send real HTTP requests, then cancel the context and check that `run` returns `nil`, which is the graceful-shutdown test. Keep a handful of these for the journeys that matter; they catch wiring mistakes no unit test can see. [Structure and dependency injection](/learn/go/services-in-go/structure-and-dependency-injection) builds the `run` function they rely on.

## What the community settled on, and where it still argues

Settled: dependencies are passed in, interfaces are small and defined by the consumer, the standard library's own seams (`io.Reader`, `fs.FS`, `http.Handler`, `http.RoundTripper`) are used before new ones are invented, handlers are tested with `httptest`, storage is tested against the real database, and `-race` runs in CI.

Still argued:

- **Fakes or generated mocks.** The Go team's code and Google's guide lean on fakes and real transports, and Code Review Comments discourages interfaces created "for mocking". Many companies run large `gomock` or `mockery` suites, valuing that any interface can be doubled in one command and that interactions are explicit. This course's position: hand-written fakes for interfaces you own, kept next to the interface and shared; generated mocks only where the interaction is the behaviour or the interface is someone else's and too large to fake.
- **Containers or a shared database.** `testcontainers-go` makes a test package self-contained, at the price of Docker on every machine and seconds of start-up per package; a shared instance is faster and needs setup outside the test. The pattern above supports both, which is where many teams end up.
- **How much to fake at all.** One school fakes every dependency so unit tests stay fast; the other, closer to Google's "Use real transports", runs the real thing whenever it is cheap enough. The numbers above settle most cases: a rolled-back transaction costs about 3 ms, so a storage layer has no excuse for a mock.

## When to break the rule

- **A package variable is acceptable for a process-wide default** that tests never vary in parallel, such as `http.DefaultTransport`. It is not a seam for behaviour.
- **Mock when the call is the contract**: an event published exactly once, no charge after a decline, a cache that must not call the backend twice. Assert on that call and nothing else.
- **Skip the real database** in packages whose logic does not depend on SQL behaviour: the domain layer above the store uses the fake, and the store itself is tested against Postgres.

## How it fails in production

**Double charges after a refactor that every test approved.** Symptom: customers charged twice when two replicas overlap. Diagnosis: the only tests of `RenewDue` were mock-based and scripted a single replica's calls; nothing exercised the state another replica leaves behind. Fix: a fake store a test can mutate between calls, and an assertion on outcomes: exactly one charge.

**The client works against every test and fails against the provider.** Symptom: production returns `415` or `400` from day one. Diagnosis: the client was tested with a canned `RoundTripper` that never examined the request. Fix: test against a fake of the provider's API on `httptest.NewTestServer` that validates what the real one validates, and add a contract check against the provider's sandbox in CI if it has one.

**A migration breaks production queries while CI is green.** Symptom: `column "renews_at" does not exist` after a deploy. Diagnosis: the store was tested with a mocked `*sql.DB` that matched SQL strings; nothing ran the migrations and the queries together. Fix: integration tests that apply the real migrations to a real Postgres, in CI, on every change.

**The suite takes twenty minutes and fails once a day.** Symptom: CI time grows with every test, and reruns pass. Diagnosis: real sleeps for backoff and timeouts, a fixed port, and a container per test. Fix: `synctest` for time, `NewTestServer` for HTTP, one container per package with transactions per test.

## What a reviewer flags

- **A package-level `var` swapped by tests.** Fix: a field or parameter, set by `main`.
- **An interface declared beside its only implementation "for testing".** Fix: define the interface where it is consumed, with only the methods used.
- **A mock that scripts every call for a test about outcomes.** Fix: a fake, and assertions on state.
- **A client test with a canned `RoundTripper`.** Fix: a fake server on `httptest.NewTestServer` or `NewServer`.
- **`time.Sleep` in a test, or an elapsed-time bound.** Fix: `synctest`, or synchronise on an event.
- **`time.Now()` called inside logic that decides something.** Fix: inject the clock, or test it in a bubble.
- **A mocked `*sql.DB`.** Fix: an integration test against Postgres with a rolled-back transaction.
- **An integration test that does not skip under `-short`.** Fix: `if testing.Short() { t.Skip(…) }`, or a build tag.
- **A fake without the real thing's errors.** Fix: not-found, duplicates and cancellation in the fake, checked by a contract suite that runs against both implementations.
- **CI without `-race`.** Fix: add it.

## Exercises

Both exercises run in the sandbox, which has no sockets, files or real sleeping: the first runs its tests in `synctest` bubbles, and in the second your code is the test double.

```exercise
id: retry-with-backoff
title: "Fix it: a retry loop that real-time tests could not check"
prompt: |
  `Retry` calls an operation until it succeeds, with exponential backoff and
  full jitter between attempts. Its old test slept for real and asserted
  that the whole thing took "less than 400ms", which took seconds in CI and
  failed on slow runners, so it was deleted.

  The tests are now rewritten to run in `testing/synctest` bubbles, where
  `time.Sleep`, timers and `time.Now` use a fake clock: an hour of backoff
  costs no real time, and every duration is exact. They pass for the happy
  path and found two bugs real time had hidden:

  - after the last attempt fails, `Retry` still sleeps a full backoff
    before returning, though nobody will call again;
  - `time.Sleep` cannot be interrupted, so when the context ends during a
    backoff, `Retry` sleeps on and keeps calling the operation. It must
    return as soon as the context ends, with an error that matches the
    context's error under `errors.Is`, and must not call the operation once
    the context has ended.

  Keep the jitter and the caps; the tests check that every wait stays
  between 0 and its backoff. Do not start goroutines.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    	"math/rand/v2"
    	"time"
    )

    // ErrPermanent marks an error that retrying cannot fix. Wrap it to stop Retry.
    var ErrPermanent = errors.New("permanent failure")

    // Policy says how many times to call and how long to wait in between.
    type Policy struct {
    	Attempts int           // calls in total, at least 1
    	Base     time.Duration // backoff before the second call; doubles after each failure
    	Max      time.Duration // cap on a single backoff
    }

    // Retry calls op until it succeeds, returns an error wrapping ErrPermanent,
    // or has been called p.Attempts times. Between calls it waits a random time
    // up to the backoff (full jitter): up to Base, then 2*Base, 4*Base, ...,
    // never more than Max. It returns op's last error, or ctx's error if ctx
    // ends first.
    func Retry(ctx context.Context, p Policy, op func(context.Context) error) error {
    	var err error
    	for attempt := range p.Attempts {
    		if err = op(ctx); err == nil || errors.Is(err, ErrPermanent) {
    			return err
    		}
    		backoff := min(p.Base<<attempt, p.Max)
    		time.Sleep(rand.N(backoff + 1))
    	}
    	return err
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    	"fmt"
    	"runtime"
    	"testing"
    	"testing/synctest"
    	"time"
    )

    // Every test runs in a synctest bubble: time.Sleep, timers and time.Now use
    // a fake clock that jumps forward when every goroutine is blocked, so a
    // one-hour backoff takes no real time and every duration is exact.

    var errUnavailable = errors.New("503 service unavailable")

    // recorder is an op that fails the first failures calls (with err) and then
    // succeeds, and records the fake time of each call.
    type recorder struct {
    	failures int
    	err      error
    	calls    []time.Time
    }

    func (r *recorder) op(ctx context.Context) error {
    	r.calls = append(r.calls, time.Now())
    	if len(r.calls) <= r.failures {
    		return r.err
    	}
    	return nil
    }

    func TestSucceedsAfterTransientFailures(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		r := &recorder{failures: 2, err: errUnavailable}
    		err := Retry(t.Context(), Policy{Attempts: 5, Base: 100 * time.Millisecond, Max: time.Second}, r.op)
    		if err != nil || len(r.calls) != 3 {
    			t.Errorf("Retry with two failures = %v after %d calls; want nil after 3", err, len(r.calls))
    		}
    	})
    }

    func TestBackoffsStayWithinTheirCaps(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		r := &recorder{failures: 10, err: errUnavailable}
    		p := Policy{Attempts: 6, Base: 100 * time.Millisecond, Max: 500 * time.Millisecond}
    		Retry(t.Context(), p, r.op)
    		if len(r.calls) != 6 {
    			t.Fatalf("calls = %d, want 6", len(r.calls))
    		}
    		caps := []time.Duration{100, 200, 400, 500, 500}
    		for i, c := range caps {
    			c *= time.Millisecond
    			if wait := r.calls[i+1].Sub(r.calls[i]); wait < 0 || wait > c {
    				t.Errorf("wait before call %d = %v, want between 0 and %v", i+2, wait, c)
    			}
    		}
    	})
    }

    func TestReturnsAtOnceAfterTheLastAttempt(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		r := &recorder{failures: 10, err: errUnavailable}
    		err := Retry(t.Context(), Policy{Attempts: 3, Base: time.Minute, Max: time.Hour}, r.op)
    		if !errors.Is(err, errUnavailable) {
    			t.Errorf("Retry when every call fails = %v, want the last error (%v)", err, errUnavailable)
    		}
    		if len(r.calls) != 3 {
    			t.Fatalf("calls = %d, want 3", len(r.calls))
    		}
    		if idle := time.Since(r.calls[2]); idle != 0 {
    			t.Errorf("Retry returned %v after the last call failed; nobody will call again, so it should not wait", idle)
    		}
    	})
    }

    func TestStopsWaitingWhenTheContextEnds(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
    		defer cancel()
    		r := &recorder{failures: 10, err: errUnavailable}
    		start := time.Now()
    		err := Retry(ctx, Policy{Attempts: 5, Base: time.Hour, Max: time.Hour}, r.op)
    		if took := time.Since(start); took != 3*time.Second {
    			t.Errorf("Retry returned after %v; the context ended after 3s, during a backoff of up to an hour", took)
    		}
    		if !errors.Is(err, context.DeadlineExceeded) {
    			t.Errorf("Retry after the deadline = %v, want an error matching context.DeadlineExceeded", err)
    		}
    		if len(r.calls) != 1 {
    			t.Errorf("calls = %d, want 1: no call after the context ended", len(r.calls))
    		}
    	})
    }

    func TestDoesNotCallOnceTheContextHasEnded(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		ctx, cancel := context.WithCancel(t.Context())
    		cancel()
    		r := &recorder{}
    		err := Retry(ctx, Policy{Attempts: 3, Base: time.Second, Max: time.Second}, r.op)
    		if !errors.Is(err, context.Canceled) || len(r.calls) != 0 {
    			t.Errorf("Retry with a cancelled context = %v after %d calls; want context.Canceled after 0", err, len(r.calls))
    		}
    	})
    }

    func TestStopsAtAPermanentError(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		bad := fmt.Errorf("card number invalid: %w", ErrPermanent)
    		r := &recorder{failures: 10, err: bad}
    		start := time.Now()
    		err := Retry(t.Context(), Policy{Attempts: 5, Base: time.Second, Max: time.Second}, r.op)
    		if !errors.Is(err, ErrPermanent) || len(r.calls) != 1 || time.Since(start) != 0 {
    			t.Errorf("Retry on a permanent error = %v after %d calls and %v; want it at once after 1 call", err, len(r.calls), time.Since(start))
    		}
    	})
    }

    func TestLeavesNothingRunning(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		ctx, cancel := context.WithTimeout(t.Context(), 2*time.Second)
    		defer cancel()
    		r := &recorder{failures: 10, err: errUnavailable}
    		Retry(ctx, Policy{Attempts: 5, Base: time.Hour, Max: time.Hour}, r.op)
    		synctest.Wait()
    		if n := runtime.NumGoroutine() - before; n > 0 {
    			t.Errorf("goroutines still running after Retry returned: %d, want 0", n)
    		}
    	})
    }
hints:
  - "Wait only between attempts: before the second and later calls, not after the last one."
  - "A wait that can be interrupted is a `select` with two cases: a timer's channel (`time.NewTimer`, stopped when you leave early) and `ctx.Done()`."
  - "When the context ends during a wait, return `ctx.Err()`; `errors.Join(ctx.Err(), err)` also keeps the last failure for whoever logs it. Check `ctx.Err()` before each call, too."
```

```exercise
id: fake-user-store
title: "Fix it: a fake that only returns what it was given"
prompt: |
  The service depends on a `Store` of users, implemented in production with
  SQL against Postgres. Its tests use `FakeStore`, an in-memory stand-in
  that someone wrote in five minutes: it saves whatever it is given and
  returns whatever it has, including a zero `User` and no error for an ID
  it has never seen. Every test of the service passes against it, and so
  does code that never handles a missing user or a duplicate email.

  The test file is the store's contract suite, the same checks the
  Postgres implementation passes. Make `FakeStore` pass it by behaving like
  the database the interface stands for:

  - `ErrNotFound` (wrapped is fine) for a missing ID in `Get`, `Update` and
    `Delete`;
  - `ErrDuplicate` when `Create` reuses an ID or an email, or `Update`
    takes another user's email; a deleted user's email is free again;
  - copies in and out: a caller that changes a `User`'s `Roles` slice after
    `Create`, or after `Get`, must not change what is stored;
  - `List` ordered by ID;
  - a context that has already ended makes every method return its error
    and change nothing.

  Make it safe for concurrent use with a mutex, as the real store is; the
  sandbox cannot check that one, a reviewer would.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    )

    // ErrNotFound and ErrDuplicate are the errors the Postgres store returns
    // (wrapped) for a missing ID and for a unique-constraint violation.
    var (
    	ErrNotFound  = errors.New("not found")
    	ErrDuplicate = errors.New("already exists")
    )

    // User is a row of the users table. ID and Email are each unique.
    type User struct {
    	ID    string
    	Email string
    	Roles []string
    }

    // Store is the interface the service depends on. The production
    // implementation runs SQL against Postgres; FakeStore must behave the same.
    type Store interface {
    	Create(ctx context.Context, u User) error         // ErrDuplicate if the ID or the email is taken
    	Get(ctx context.Context, id string) (User, error) // ErrNotFound if there is no such user
    	Update(ctx context.Context, u User) error         // ErrNotFound if missing; ErrDuplicate if the new email is taken
    	Delete(ctx context.Context, id string) error      // ErrNotFound if there is no such user
    	List(ctx context.Context) ([]User, error)         // every user, ordered by ID
    }

    // FakeStore is an in-memory Store for tests of code that depends on Store.
    type FakeStore struct {
    	users map[string]User
    }

    func NewFakeStore() *FakeStore {
    	return &FakeStore{users: make(map[string]User)}
    }

    func (f *FakeStore) Create(ctx context.Context, u User) error {
    	f.users[u.ID] = u
    	return nil
    }

    func (f *FakeStore) Get(ctx context.Context, id string) (User, error) {
    	return f.users[id], nil
    }

    func (f *FakeStore) Update(ctx context.Context, u User) error {
    	f.users[u.ID] = u
    	return nil
    }

    func (f *FakeStore) Delete(ctx context.Context, id string) error {
    	delete(f.users, id)
    	return nil
    }

    func (f *FakeStore) List(ctx context.Context) ([]User, error) {
    	var out []User
    	for _, u := range f.users {
    		out = append(out, u)
    	}
    	return out, nil
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    	"testing"

    	"github.com/google/go-cmp/cmp"
    )

    // This is the store's contract test suite. In the real project the same
    // functions also run against the Postgres store (with -short skipping it),
    // which is what keeps the fake honest; here they run against FakeStore.

    var _ Store = (*FakeStore)(nil)

    var (
    	ada   = User{ID: "u1", Email: "ada@example.com", Roles: []string{"admin"}}
    	grace = User{ID: "u2", Email: "grace@example.com"}
    )

    func newStore(t *testing.T, users ...User) Store {
    	t.Helper()
    	s := NewFakeStore()
    	for _, u := range users {
    		if err := s.Create(t.Context(), u); err != nil {
    			t.Fatalf("Create(%q): %v", u.ID, err)
    		}
    	}
    	return s
    }

    func TestCreatedUserCanBeRead(t *testing.T) {
    	s := newStore(t, ada)
    	got, err := s.Get(t.Context(), "u1")
    	if err != nil {
    		t.Fatalf("Get(%q): %v", "u1", err)
    	}
    	if diff := cmp.Diff(ada, got); diff != "" {
    		t.Errorf("Get(%q) mismatch (-want +got):\n%s", "u1", diff)
    	}
    }

    func TestMissingUserIsNotFound(t *testing.T) {
    	s := newStore(t, ada)
    	if _, err := s.Get(t.Context(), "nobody"); !errors.Is(err, ErrNotFound) {
    		t.Errorf("Get(%q) error = %v, want ErrNotFound", "nobody", err)
    	}
    	if err := s.Update(t.Context(), User{ID: "nobody", Email: "x@example.com"}); !errors.Is(err, ErrNotFound) {
    		t.Errorf("Update(%q) error = %v, want ErrNotFound", "nobody", err)
    	}
    	if err := s.Delete(t.Context(), "nobody"); !errors.Is(err, ErrNotFound) {
    		t.Errorf("Delete(%q) error = %v, want ErrNotFound", "nobody", err)
    	}
    }

    func TestCreateRejectsATakenIDOrEmail(t *testing.T) {
    	s := newStore(t, ada)
    	if err := s.Create(t.Context(), User{ID: "u1", Email: "other@example.com"}); !errors.Is(err, ErrDuplicate) {
    		t.Errorf("Create with a taken ID: error = %v, want ErrDuplicate", err)
    	}
    	if err := s.Create(t.Context(), User{ID: "u9", Email: "ada@example.com"}); !errors.Is(err, ErrDuplicate) {
    		t.Errorf("Create with a taken email: error = %v, want ErrDuplicate", err)
    	}
    	got, err := s.Get(t.Context(), "u1")
    	if err != nil || got.Email != "ada@example.com" {
    		t.Errorf("after the rejected Creates, Get(%q) = %+v, %v; want ada unchanged", "u1", got, err)
    	}
    }

    func TestUpdateRejectsAnEmailTakenByAnotherUser(t *testing.T) {
    	s := newStore(t, ada, grace)
    	if err := s.Update(t.Context(), User{ID: "u2", Email: "ada@example.com"}); !errors.Is(err, ErrDuplicate) {
    		t.Errorf("Update(u2) to ada's email: error = %v, want ErrDuplicate", err)
    	}
    	if err := s.Update(t.Context(), User{ID: "u1", Email: "ada@example.com", Roles: []string{"owner"}}); err != nil {
    		t.Errorf("Update(u1) keeping its own email: %v, want nil", err)
    	}
    }

    func TestDeletedUserIsGone(t *testing.T) {
    	s := newStore(t, ada, grace)
    	if err := s.Delete(t.Context(), "u1"); err != nil {
    		t.Fatalf("Delete(%q): %v", "u1", err)
    	}
    	if _, err := s.Get(t.Context(), "u1"); !errors.Is(err, ErrNotFound) {
    		t.Errorf("Get after Delete: error = %v, want ErrNotFound", err)
    	}
    	if err := s.Create(t.Context(), User{ID: "u3", Email: "ada@example.com"}); err != nil {
    		t.Errorf("Create with a deleted user's email: %v, want nil (the email is free again)", err)
    	}
    }

    func TestStoredUsersAreCopies(t *testing.T) {
    	s := NewFakeStore()
    	u := User{ID: "u1", Email: "ada@example.com", Roles: []string{"admin"}}
    	if err := s.Create(t.Context(), u); err != nil {
    		t.Fatal(err)
    	}
    	u.Roles[0] = "intruder" // the caller reuses its slice
    	got, _ := s.Get(t.Context(), "u1")
    	got.Roles[0] = "visitor" // the caller edits what it read
    	again, _ := s.Get(t.Context(), "u1")
    	if diff := cmp.Diff([]string{"admin"}, again.Roles); diff != "" {
    		t.Errorf("stored roles changed by the caller's slices (-want +got):\n%s\nA database returns copies; the fake must too.", diff)
    	}
    }

    func TestListIsOrderedByID(t *testing.T) {
    	s := newStore(t, User{ID: "u3", Email: "c@example.com"}, User{ID: "u1", Email: "a@example.com"}, User{ID: "u2", Email: "b@example.com"})
    	got, err := s.List(t.Context())
    	if err != nil {
    		t.Fatal(err)
    	}
    	var ids []string
    	for _, u := range got {
    		ids = append(ids, u.ID)
    	}
    	if diff := cmp.Diff([]string{"u1", "u2", "u3"}, ids); diff != "" {
    		t.Errorf("List() IDs mismatch (-want +got):\n%s", diff)
    	}
    }

    func TestACancelledContextChangesNothing(t *testing.T) {
    	s := newStore(t, ada)
    	ctx, cancel := context.WithCancel(t.Context())
    	cancel()
    	if err := s.Create(ctx, grace); !errors.Is(err, context.Canceled) {
    		t.Errorf("Create with a cancelled context: error = %v, want context.Canceled", err)
    	}
    	if err := s.Delete(ctx, "u1"); !errors.Is(err, context.Canceled) {
    		t.Errorf("Delete with a cancelled context: error = %v, want context.Canceled", err)
    	}
    	if _, err := s.Get(ctx, "u1"); !errors.Is(err, context.Canceled) {
    		t.Errorf("Get with a cancelled context: error = %v, want context.Canceled", err)
    	}
    	if _, err := s.List(ctx); !errors.Is(err, context.Canceled) {
    		t.Errorf("List with a cancelled context: error = %v, want context.Canceled", err)
    	}
    	users, _ := s.List(t.Context())
    	if len(users) != 1 || users[0].ID != "u1" {
    		t.Errorf("after the cancelled calls, List() = %+v; want only u1", users)
    	}
    }
hints:
  - "Start with the errors: each method that looks a user up checks the map's `ok` and returns `fmt.Errorf(\"user %q: %w\", id, ErrNotFound)`."
  - "A unique email is a constraint across rows: before storing, look for another user with the same email (skipping the user being updated)."
  - "`slices.Clone` copies a slice. Clone `Roles` on the way in and on the way out, and sort `List`'s result with `slices.SortFunc`."
```

## Try it locally

The client example's loopback test listens on a real port, so it runs on your machine, not in the sandbox. Save this as `payments_test.go` in a new directory, run `go mod init payments`, then `go test -v .`:

```go
package payments

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"
	"testing/synctest"
	"time"
)

// Client calls the payment provider's HTTP API.
type Client struct {
	BaseURL string       // "https://api.payments.example" in production
	HTTP    *http.Client // injected: timeouts, TLS and test servers come from here
}

func (c *Client) Charge(ctx context.Context, customer string, cents int64) (string, error) {
	body, err := json.Marshal(map[string]any{"customer": customer, "amount": cents})
	if err != nil {
		return "", err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.BaseURL+"/v1/charges", bytes.NewReader(body))
	if err != nil {
		return "", err
	}
	req.Header.Set("Content-Type", "application/json")
	resp, err := c.HTTP.Do(req)
	if err != nil {
		return "", fmt.Errorf("charge %s: %w", customer, err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusCreated {
		return "", fmt.Errorf("charge %s: %s", customer, resp.Status)
	}
	var out struct {
		ID string `json:"id"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&out); err != nil {
		return "", fmt.Errorf("charge %s: decoding response: %w", customer, err)
	}
	return out.ID, nil
}

// fakeAPI is a fake of the provider: the endpoint the client uses,
// implemented in memory, with the provider's validation and its decline.
type fakeAPI struct {
	mu      sync.Mutex
	charges []string
	delay   time.Duration
}

func (f *fakeAPI) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost || r.URL.Path != "/v1/charges" {
		http.NotFound(w, r)
		return
	}
	if r.Header.Get("Content-Type") != "application/json" {
		http.Error(w, "want application/json", http.StatusUnsupportedMediaType)
		return
	}
	var in struct {
		Customer string `json:"customer"`
		Amount   int64  `json:"amount"`
	}
	if err := json.NewDecoder(r.Body).Decode(&in); err != nil || in.Amount <= 0 {
		http.Error(w, "bad charge", http.StatusBadRequest)
		return
	}
	select {
	case <-time.After(f.delay): // a slow provider
	case <-r.Context().Done(): // the client gave up
		return
	}
	if in.Customer == "cus-declined" {
		http.Error(w, "card declined", http.StatusPaymentRequired)
		return
	}
	f.mu.Lock()
	f.charges = append(f.charges, in.Customer)
	id := fmt.Sprintf("ch_%d", len(f.charges))
	f.mu.Unlock()
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(http.StatusCreated)
	json.NewEncoder(w).Encode(map[string]string{"id": id})
}

func TestChargeOverLoopback(t *testing.T) {
	srv := httptest.NewServer(&fakeAPI{})
	defer srv.Close()
	c := &Client{BaseURL: srv.URL, HTTP: srv.Client()}

	id, err := c.Charge(t.Context(), "cus-1", 900)
	if err != nil || id != "ch_1" {
		t.Fatalf("Charge(%q, 900) = %q, %v; want %q, nil", "cus-1", id, err, "ch_1")
	}
	t.Logf("charged over %s", srv.URL)
	if _, err := c.Charge(t.Context(), "cus-declined", 900); err == nil {
		t.Errorf("Charge(%q, 900) succeeded; want the decline", "cus-declined")
	} else {
		t.Logf("declined: %v", err)
	}
}

func TestChargeInMemory(t *testing.T) {
	srv := httptest.NewTestServer(t, &fakeAPI{})
	c := &Client{BaseURL: "https://api.payments.example", HTTP: srv.Client()}

	id, err := c.Charge(t.Context(), "cus-1", 900)
	if err != nil || id != "ch_1" {
		t.Fatalf("Charge(%q, 900) = %q, %v; want %q, nil", "cus-1", id, err, "ch_1")
	}
}

func TestChargeGivesUpAtTheClientTimeout(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		srv := httptest.NewTestServer(t, &fakeAPI{delay: time.Minute})
		hc := srv.Client()
		hc.Timeout = 5 * time.Second
		c := &Client{BaseURL: "https://api.payments.example", HTTP: hc}

		start := time.Now()
		_, err := c.Charge(t.Context(), "cus-1", 900)
		if took := time.Since(start); err == nil || took != 5*time.Second {
			t.Errorf("Charge against a stalled provider: err = %v after %v; want an error after 5s", err, took)
		}
		t.Logf("%v after %v", err, time.Since(start))
	})
}
```

```text
$ go test -v .
=== RUN   TestChargeOverLoopback
    payments_test.go:101: charged over http://127.0.0.1:39221
    payments_test.go:105: declined: charge cus-declined: 402 Payment Required
--- PASS: TestChargeOverLoopback (0.04s)
=== RUN   TestChargeInMemory
--- PASS: TestChargeInMemory (0.00s)
=== RUN   TestChargeGivesUpAtTheClientTimeout
    payments_test.go:131: charge cus-1: Post "https://api.payments.example/v1/charges": context deadline exceeded after 5s
--- PASS: TestChargeGivesUpAtTheClientTimeout (0.00s)
PASS
ok  	payments	0.048s
```

The loopback port changes on every run; the in-memory and `synctest` tests take no measurable real time.

For the database you need Docker. Save this as `store_test.go` in another module, run `go get github.com/jackc/pgx/v5 github.com/testcontainers/testcontainers-go/modules/postgres`, then `go test -v .` (the test starts its own container) or `go test -short -v .` (both tests report `SKIP` with `integration test: needs Postgres`):

```go
package store

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"log"
	"os"
	"testing"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/testcontainers/testcontainers-go"
	"github.com/testcontainers/testcontainers-go/modules/postgres"
)

var ErrDuplicate = errors.New("already exists")

// DBTX is satisfied by *pgxpool.Pool and by pgx.Tx, so the same store runs
// on the pool in production and inside a test's transaction.
type DBTX interface {
	Exec(ctx context.Context, sql string, args ...any) (pgconn.CommandTag, error)
	QueryRow(ctx context.Context, sql string, args ...any) pgx.Row
}

type Store struct{ db DBTX }

func (s *Store) CreateCustomer(ctx context.Context, id, email string) error {
	_, err := s.db.Exec(ctx, "INSERT INTO customers (id, email) VALUES ($1, $2)", id, email)
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) && pgErr.Code == "23505" { // unique_violation
		return fmt.Errorf("customer %s <%s>: %w", id, email, ErrDuplicate)
	}
	return err
}

const schema = `CREATE TABLE IF NOT EXISTS customers (id text PRIMARY KEY, email text UNIQUE NOT NULL)`

var testDB *pgxpool.Pool // shared by every test in the package

func TestMain(m *testing.M) {
	flag.Parse()
	if testing.Short() {
		m.Run() // integration tests skip themselves
		return
	}
	ctx := context.Background()
	url := os.Getenv("TEST_DATABASE_URL") // a shared local instance or a CI service
	if url == "" {
		pg, err := postgres.Run(ctx, "postgres:17-alpine",
			postgres.WithDatabase("app"),
			postgres.WithPassword("test"),
			postgres.BasicWaitStrategies(),
		)
		if err != nil {
			log.Fatalf("starting Postgres: %v", err)
		}
		defer testcontainers.TerminateContainer(pg)
		if url, err = pg.ConnectionString(ctx, "sslmode=disable"); err != nil {
			log.Fatal(err)
		}
	}
	pool, err := pgxpool.New(ctx, url)
	if err != nil {
		log.Fatal(err)
	}
	defer pool.Close()
	if _, err := pool.Exec(ctx, schema); err != nil {
		log.Fatalf("migrating: %v", err)
	}
	testDB = pool
	m.Run()
}

// testTx returns a transaction that is rolled back when the test ends, so
// each test sees the migrated schema and none of the other tests' rows.
func testTx(t *testing.T) pgx.Tx {
	t.Helper()
	if testing.Short() {
		t.Skip("integration test: needs Postgres")
	}
	tx, err := testDB.Begin(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	// t.Context() is already cancelled when cleanups run.
	t.Cleanup(func() { tx.Rollback(context.Background()) })
	return tx
}

func TestCreateCustomerRejectsADuplicateEmail(t *testing.T) {
	t.Parallel()
	s := &Store{db: testTx(t)}
	if err := s.CreateCustomer(t.Context(), "cus-1", "ada@example.com"); err != nil {
		t.Fatalf("CreateCustomer(cus-1): %v", err)
	}
	err := s.CreateCustomer(t.Context(), "cus-2", "ada@example.com")
	if !errors.Is(err, ErrDuplicate) {
		t.Errorf("CreateCustomer(cus-2) with a taken email = %v, want ErrDuplicate", err)
	}
}

func TestCreateCustomerAcceptsTheSameEmailInAnotherTest(t *testing.T) {
	t.Parallel()
	s := &Store{db: testTx(t)}
	if err := s.CreateCustomer(t.Context(), "cus-1", "ada@example.com"); err != nil {
		t.Errorf("CreateCustomer(cus-1): %v (did another test's row leak?)", err)
	}
}
```

Run against a Postgres container started by hand (`docker run -e POSTGRES_PASSWORD=test -p 127.0.0.1:47321:5432 postgres:17-alpine`, then `TEST_DATABASE_URL=postgres://postgres:test@127.0.0.1:47321/postgres go test -v .`), both tests ran in parallel, each in its own transaction:

```text
=== RUN   TestCreateCustomerRejectsADuplicateEmail
=== PAUSE TestCreateCustomerRejectsADuplicateEmail
=== RUN   TestCreateCustomerAcceptsTheSameEmailInAnotherTest
=== PAUSE TestCreateCustomerAcceptsTheSameEmailInAnotherTest
=== CONT  TestCreateCustomerRejectsADuplicateEmail
=== CONT  TestCreateCustomerAcceptsTheSameEmailInAnotherTest
--- PASS: TestCreateCustomerRejectsADuplicateEmail (0.01s)
--- PASS: TestCreateCustomerAcceptsTheSameEmailInAnotherTest (0.01s)
PASS
ok  	examples	0.095s
```

## Senior signals

- You design seams into the code (consumer-defined interfaces, function values, fields set by `main`) rather than forcing them open with package variables, and you can say what not to abstract.
- You use stub, fake, spy and mock precisely, prefer fakes that behave like the real thing, and keep mocks for the cases where the interaction is the behaviour.
- You test handlers with `httptest.NewRecorder` and clients against a real server, and you know Go 1.27's `NewTestServer` removes ports from the picture.
- You control time with an injected clock when time is data and with `synctest` when code waits, and you know its rules: durable blocking, time stopping with the root, bubble-owned channels.
- You test storage against a real Postgres, isolate tests with rolled-back transactions, start one container per package, and can quote what each costs.
- You can name the usual causes of a flaky Go test and the fix for each, and `-race` is in your CI.

## Check yourself

```quiz
- q: |-
    This test passes 1,000 runs in a row with `go test -count=200`. What does `go test -race -count=50` most likely report?

    ```go
    		t.Run(tc.name, func(t *testing.T) {
    			t.Parallel()
    			now = func() time.Time { return tc.today }
    			var charged bool
    			charge = func(context.Context, string, int64) error { charged = true; return nil }
    			if err := Renew(t.Context(), &Subscription{RenewsAt: due}); err != nil {
    				t.Fatal(err)
    			}
    			if charged != tc.charged {
    				t.Errorf("Renew on %s: charged = %t, want %t", tc.today.Format(time.DateOnly), charged, tc.charged)
    			}
    		})
    ```
  options: ["A data race on the package variables, failing the subtests that hit it", "Nothing: a race that never changes the result is not reported", "A compile error: a closure cannot assign to a package variable", "A deadlock, because parallel subtests wait on each other's globals"]
  answer: 0
  explanation: >-
    Both parallel subtests write the package-level now and charge, so the writes are unsynchronised; the race detector reports any such pair it observes, whether or not the result happened to be wrong, and marks the test failed ("race detected during execution of test"). Measured, it reported the race in four of six runs of fifty. The fix is a seam in the design: pass the clock and the charger in, and each subtest gets its own.
- q: |-
    `RenewDue` is refactored to re-read each subscription with `Get` before charging it. Behaviour for this test's case is unchanged. What happens to the test?

    ```go
    func TestRenewDueWithMock(t *testing.T) {
    	jan := time.Date(2026, 1, 15, 0, 0, 0, 0, time.UTC)
    	due := []Subscription{{ID: "sub-1", Customer: "cus-1", Cents: 900, RenewsAt: jan}}
    	store := newMockStore(t, due, "ListDue", "Save sub-1")
    	r := &Renewer{Store: store, Payments: &fakeCharger{}, Now: func() time.Time { return jan }}

    	if n, err := r.RenewDue(t.Context()); err != nil || n != 1 {
    		t.Fatalf("RenewDue() = %d, %v; want 1, nil", n, err)
    	}
    }
    ```
  options: ["It fails to compile until the mock gains a Get method", "It passes, since the customer is still charged once", "It fails on the unexpected `Get`, though nothing is wrong", "It passes, but only if the mock ignores call order"]
  answer: 2
  explanation: >-
    The mock scripts the calls it expects, ListDue then Save, so the new Get call fails the test ("unexpected call Get sub-1; expected [Save sub-1]") although the outcome is identical. That is an over-specified test: it checks how RenewDue talks to the store, not what it achieves. A fake store with assertions on the charges and on the stored subscription passes the refactor and can also test the double-charge it fixes.
- q: |-
    What does this `synctest` test report?

    ```go
    		go func() {
    			tick := time.NewTicker(time.Second)
    			defer tick.Stop()
    			for {
    				select {
    				case <-tick.C:
    				case <-stop:
    					return
    				}
    			}
    		}()
    		time.Sleep(3 * time.Second)
    		// missing: close(stop)
    ```
  options: ["It passes at once; the goroutine is abandoned", "It panics: blocked goroutines remain in the bubble", "It passes after three seconds of real time", "It hangs until the test binary's timeout"]
  answer: 1
  explanation: >-
    In a bubble the Sleep takes no real time, and the ticker goroutine is durably blocked in a select on bubble channels. When the root function returns, time stops advancing, so that goroutine can never be woken, and synctest.Test panics with "deadlock: main bubble goroutine has exited but blocked goroutines remain", printing the goroutine's stack. Closing stop before returning fixes it, which makes synctest a goroutine-leak detector.
- q: |-
    A team tests its payment client with this transport. Which bug can such a test never catch?

    ```go
    	canned := roundTripFunc(func(r *http.Request) (*http.Response, error) {
    		return &http.Response{
    			StatusCode: http.StatusCreated,
    			Header:     http.Header{"Content-Type": {"application/json"}},
    			Body:       io.NopCloser(strings.NewReader(`{"id":"ch_1"}`)),
    		}, nil
    	})
    ```
  options: ["Treating a 201 status as a failure", "Sending the request without a `Content-Type` header", "Mis-decoding the `id` field from the response body", "Returning the charge ID with a typo in the field name"]
  answer: 1
  explanation: >-
    The canned transport answers every request the same way without reading it, so anything wrong with the request (its headers, path, method or body) goes unnoticed; a client that forgot Content-Type passed this test and got 415 from a fake API server. The response-handling bugs are visible here, because the canned response is decoded. Google's "Use real transports" advice is to run the real client against a test server, such as httptest.NewTestServer with a fake of the API.
- q: >-
    Each integration test runs in its own transaction, rolled back at the end. Which behaviour can those tests not observe?
  options: ["A unique constraint rejecting a duplicate insert", "A query returning rows in the wrong order", "A foreign key rejecting an orphaned row", "A trigger or deferred constraint that runs at commit"]
  answer: 3
  explanation: >-
    Inside the transaction, immediate constraints, ordering and foreign keys behave as in production, so those are tested. Anything that happens only on commit (deferred constraints, commit-time triggers, code that commits or opens its own transaction) never runs, because the test rolls back instead. Use a database per test, created from a migrated template, for those cases; measured here it costs about 115 to 144 ms against 3 ms for a rolled-back transaction.
```
