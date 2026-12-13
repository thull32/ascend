---
slug: errgroup-and-bounded-parallelism
title: "errgroup and bounded parallelism: N things at once, k at a time, stop on the first failure"
description: Why the hand-rolled fan-out with a WaitGroup, an error channel and a mutex hides four bugs, how errgroup's Go, Wait, WithContext, SetLimit and TryGo replace it, collecting results without a lock, errgroup against a semaphore and a worker pool measured, why unbounded fan-out over user input is an incident, and singleflight's sharp edges.
minutes: 55
difficulty: medium
tags: [go, golang, errgroup, singleflight, semaphore, worker-pool, bounded-parallelism, cache-stampede, concurrency]
---
A page needs the profiles of the forty people in a team, from a profile service that answers in 10 ms and does not like more than eight requests at a time from one caller. In Python you would not think twice:

```python
async def fetch_all(ids: list[str]) -> list[Profile]:
    sem = asyncio.Semaphore(8)

    async def one(i: str) -> Profile:
        async with sem:
            return await fetch_profile(i)

    return await asyncio.gather(*(one(i) for i in ids))
```

or, with threads, `list(ThreadPoolExecutor(max_workers=8).map(fetch_profile, ids))`. Both hand you three things without being asked: the results come back in the order of `ids`, at most eight calls run at once, and the first exception reaches the caller. Go's `go` statement gives you none of them, so the first-month port assembles them from parts: a `WaitGroup` to wait, a channel for the error, a mutex around the results, a buffered channel as a semaphore.

```go
// FetchAll fetches every profile, at most limit at a time, and returns them
// in the order of ids, or the first error.
func FetchAll(ctx context.Context, ids []string, limit int) ([]Profile, error) {
	var (
		wg       sync.WaitGroup
		mu       sync.Mutex
		profiles []Profile
		errc     = make(chan error, 1)
		sem      = make(chan struct{}, limit)
	)
	for _, id := range ids {
		wg.Add(1)
		go func() {
			defer wg.Done()
			sem <- struct{}{}
			defer func() { <-sem }()
			p, err := fetchProfile(ctx, id)
			if err != nil {
				errc <- err
				return
			}
			mu.Lock()
			profiles = append(profiles, p)
			mu.Unlock()
		}()
	}
	wg.Wait()
	close(errc)
	if err := <-errc; err != nil {
		return nil, err
	}
	return profiles, nil
}
```

It compiles, `go vet` and staticcheck are silent, and with four healthy ids it returns four profiles. It has four bugs. Run it from a `main` with ids `a b c d`, then with two failing ids (each fetch takes 10 ms; ids starting with `x` fail):

```text
$ ./handrolled a b c d
[{a user a} {d user d} {c user c} {b user b}] <nil>
$ ./handrolled a x c x
fatal error: all goroutines are asleep - deadlock!

goroutine 1 [sync.WaitGroup.Wait]:
…
main.FetchAll(…)
	/…/handrolled.go:58 +0x1fc
…
goroutine 22 [chan send]:
main.FetchAll.func1()
	/…/handrolled.go:50 +0x2c5
created by main.FetchAll in goroutine 1
	/…/handrolled.go:44 +0x105
```

1. **The second error hangs the call.** `errc` has room for one error and nobody reads it until `wg.Wait()` returns. The second failing goroutine blocks on its send, so it never calls `Done`, so `Wait` never returns. In a command-line program the runtime notices that every goroutine is asleep; in a server something is always running, so the request simply never answers, and the goroutines stay parked until the process restarts.
2. **The results are in completion order.** `append` under a lock records whoever finished first: `d` before `b` above. The doc comment promises the order of `ids`, and a caller that zips results with ids attaches the wrong profile to the wrong person.
3. **Nothing is cancelled.** After the first failure the call's answer is already decided, but every other fetch runs to the end, and the ones still waiting for the semaphore start after the failure.
4. **The limit bounds fetches, not goroutines.** All `len(ids)` goroutines are created at once and park on `sem`. Forty is harmless; the same function called with 100,000 ids from a batch endpoint creates 100,000 goroutines before the first fetch returns.

None of these needs exotic timing; each is a consequence of the shape. The review comment is "use errgroup", and this lesson is about why that is the right comment, what errgroup does and does not do for you, and the two other shapes it competes with. It assumes goroutine ownership and `WaitGroup` from [goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes), channels and `select` from [channels and select](/learn/go/concurrency/channels-and-select), and `context` from [context and cancellation](/learn/go/concurrency/context-and-cancellation).

## errgroup: the standard shape

`golang.org/x/sync/errgroup` lives in the Go project's `x/` repositories: maintained by the Go team, versioned separately from the standard library, and a dependency most Go services already have. The same function:

```go
// FetchAll fetches every profile, at most limit at a time, and returns them
// in the order of ids, or the first error.
func FetchAll(ctx context.Context, ids []string, limit int) ([]Profile, error) {
	g, ctx := errgroup.WithContext(ctx)
	g.SetLimit(limit)
	profiles := make([]Profile, len(ids))
	for i, id := range ids {
		g.Go(func() error {
			p, err := fetchProfile(ctx, id)
			if err != nil {
				return fmt.Errorf("profile %s: %w", id, err)
			}
			profiles[i] = p // each goroutine writes only its own element
			return nil
		})
	}
	if err := g.Wait(); err != nil {
		return nil, err
	}
	return profiles, nil
}
```

Each of the four bugs is gone, and each is gone because of a specific mechanism. The package is 151 lines (v0.25.0, the version this track pins), and reading it is the fastest way to trust it. A `Group` is a `sync.WaitGroup`, a `sync.Once` guarding one `err` field, an optional cancel function, and an optional buffered channel used as a semaphore:

- **`Go(f)`** sends a token into the semaphore channel if there is one (blocking while it is full), calls `wg.Add(1)`, and starts a goroutine that runs `f`. When `f` returns, the goroutine releases its token and calls `Done`. If `f` returned an error, `errOnce.Do` stores it and calls the cancel function. `Once` is why only the first error is kept and why a second error cannot block anything: nothing is sent anywhere.
- **`Wait`** waits on the `WaitGroup`, then cancels the context (if there is one) and returns the stored error. Because it waits for every goroutine, `FetchAll` cannot return while a goroutine is still writing into `profiles`.
- **`WithContext(ctx)`** derives a context with `context.WithCancelCause` and gives the group its cancel function. The first error cancels it, with that error as the cause, so every sibling that honours `ctx` stops.
- **`SetLimit(n)`** makes the semaphore channel with capacity `n`. Because `Go` acquires the token *before* it starts the goroutine, the limit bounds goroutines, not only work: the loop itself blocks.

Trace the second run of the same program, now with errgroup: ids `a x1 c x2 e f`, limit 2, a failing fetch fails after 5 ms and a good one answers after 10 ms.

| Time | Loop in `FetchAll` | Goroutines in the group | Group state |
|---|---|---|---|
| 0 | `Go(a)`, `Go(x1)` start; `Go(c)` blocks: 2 tokens held | `a` and `x1` fetching | no error, ctx live |
| 5 ms | | `x1` fails: `errOnce` stores `profile x1: not found`, cancels ctx; `x1` releases its token | error set, ctx cancelled |
| 5 ms | `Go(c)` gets the token; then `x2`, `e`, `f` in turn | `a` sees `ctx.Done()` and returns `context.Canceled`; `c`, `x2`, `e`, `f` each start, see a cancelled ctx and return at once | their errors are discarded by `Once` |
| 5 ms | `Wait` returns `profile x1: not found` | none left | |

```text
[{a user a} {b user b} {c user c} {d user d}] <nil>
  took 21ms; fetches completed 4, cancelled 0
[] profile x1: not found
  took 5ms; fetches completed 1, cancelled 5
```

The healthy run takes two rounds of 10 ms, as a limit of 2 over four ids should. The failing run returns at 5 ms, the moment its answer is decided, with one fetch completed and five cancelled. Notice what errgroup did not do: it did not skip the ids that were still queued. `Go` started `c`, `x2`, `e` and `f` after the cancellation, and they were cheap only because `fetchProfile` checks its context first. If your function does expensive set-up before its first context-aware call, begin it with `if err := ctx.Err(); err != nil { return err }`.

### What happens to the other errors

`Wait` returns the first error and the rest are dropped. That is the right default for "the answer is all or nothing", and after a cancellation most of the dropped errors are `context.Canceled` anyway, which would only be noise. Two follow-ups:

- **The cause is on the context.** Inside a sibling, `ctx.Err()` says only `context canceled`; `context.Cause(ctx)` returns the error that cancelled the group. Log the cause, not the symptom.
- **When you want every error**, drop `WithContext` (one failure must not cancel the others) and give each goroutine its own slot, exactly as for results:

```go
// CheckAll runs every check, at most 8 at a time, and returns every failure.
func CheckAll(ctx context.Context, checks []Check) error {
	errs := make([]error, len(checks))
	var g errgroup.Group
	g.SetLimit(8)
	for i, check := range checks {
		g.Go(func() error {
			errs[i] = check(ctx)
			return nil // never fail the group: we want every result
		})
	}
	g.Wait()
	return errors.Join(errs...)
}
```

`errors.Join` (Go 1.20) skips nil errors and returns nil when all are nil. A zero `errgroup.Group` is valid: no limit, no cancellation, a `WaitGroup` that also carries an error.

### The derived context dies with `Wait`

`g, ctx := errgroup.WithContext(ctx)` shadows the caller's context, which is the idiomatic spelling and also the source of the package's most common bug. The documentation says the derived context is cancelled the first time a function returns an error *or the first time `Wait` returns*. So this fails on the success path:

```go
func LoadPage(ctx context.Context, userID string) (Page, error) {
	var p Page
	g, ctx := errgroup.WithContext(ctx) // shadows the caller's ctx
	g.Go(func() (err error) {
		p.Profile, err = call(ctx, "profile")
		return err
	})
	g.Go(func() (err error) {
		p.Orders, err = call(ctx, "orders")
		return err
	})
	if err := g.Wait(); err != nil {
		return Page{}, err
	}
	var err error
	p.Recommendations, err = call(ctx, "recommendations") // ctx is cancelled now
	return p, err
}
```

```text
{Profile:profile ok Orders:orders ok Recommendations:}
recommendations: context canceled
```

Both concurrent calls succeeded and the page still fails, with an error that suggests the client went away. When code follows a `Wait`, either name the group's context differently (`g, gctx := …`) or put the group in its own function so the shadowing ends with it. (`LoadPage` also shows that fields of one struct written by different goroutines are as safe as distinct slice elements: they are distinct variables.)

### `SetLimit`, `TryGo`, and the producer

`SetLimit` is backpressure on the loop that calls `Go`: while the limit is reached, the caller blocks, so a producer reading work from a file or a queue slows to the pace of the workers instead of buffering everything. Two edges from the source: changing the limit while goroutines are active panics, and a limit of 0 means `Go` can never start anything, so it blocks forever.

`TryGo(f)` is the non-blocking variant: it starts `f` if a slot is free and returns `false` otherwise. It is for callers that have something better to do than wait: run the task inline, drop an optional refresh, or answer "busy". Most code wants `Go`.

### A panic in a group goroutine

A group goroutine is still a goroutine, and an unrecovered panic in any goroutine ends the process. With the version this track pins, a `recover` in the caller of `Wait` does not help:

```go
func process(items []string) (err error) {
	defer func() {
		if r := recover(); r != nil { // never runs: the panic is on another goroutine
			err = fmt.Errorf("recovered: %v", r)
		}
	}()
	var g errgroup.Group
	for _, it := range items {
		g.Go(func() error {
			var m map[string]int
			m[it]++ // a nil map: panics
			return nil
		})
	}
	return g.Wait()
}
```

```text
panic: assignment to entry in nil map

goroutine 7 [running]:
main.process.func2()
	/…/errgroup_panic.go:22 +0x25
golang.org/x/sync/errgroup.(*Group).Go.func1()
	/…/golang.org/x/sync@v0.25.0/errgroup/errgroup.go:93 +0x50
created by golang.org/x/sync/errgroup.(*Group).Go in goroutine 1
	/…/golang.org/x/sync@v0.25.0/errgroup/errgroup.go:78 +0xa5
```

This changed, and older blog posts describe the other behaviour. x/sync v0.14.0 and v0.15.0 (April and May 2025) recovered panics in `Go` and re-raised them from `Wait`; the same program built against v0.15.0 prints `recovered: recovered from errgroup.Group: assignment to entry in nil map` followed by the goroutine's stack. v0.16.0 (June 2025) removed that again, and the comment left in the source gives the reasons: re-raising delays the panic arbitrarily, turns its stack into a value that crash reporting cannot see, and can deadlock if the panic leaves the program unable to reach `Wait`. Check your `go.mod` before relying on either. If a task can panic on bad input and you want an error instead, recover inside the function you pass to `Go`, at the boundary where you know what the input was.

## Collecting results without a mutex

`profiles[i] = p` from several goroutines at once is not a data race, and it is worth knowing why rather than remembering that it works. The memory model defines a data race as a write to a memory location happening concurrently with another read or write to that same location, and it treats an access to an array or struct as accesses to its individual elements and fields. Each element of a slice is its own location, so goroutines writing different indices never touch the same one. Reading the slice after `Wait` is safe because `Wait` returns only after every `Done`, and the documentation of `Done` says, in the memory model's terms, that a call to `Done` "synchronizes before" the return of any `Wait` call that it unblocks. The same reasoning covers distinct struct fields, as in `LoadPage`.

The pre-sized slice is also the cheapest option: no lock, no channel, results in input order for free. Reach for something else when the shape of the output is not known in advance:

| Output | Shape | Why |
|---|---|---|
| One result per input | `out := make([]T, len(in))`, write `out[i]` | Distinct variables; order kept |
| A variable number per input (search hits, child pages) | `parts := make([][]T, len(in))`, then `slices.Concat(parts...)` after `Wait` | Still one slot per goroutine |
| A map keyed by something the task computes | A mutex around the map, or per-goroutine maps merged after `Wait` | Concurrent map writes are a fatal error (the next lesson shows it) |
| A running aggregate (a sum, a max) | An `atomic.Int64`, or per-slot partials summed after `Wait` | One word, or no sharing at all |
| Results the caller consumes while work continues | A channel, closed by the coordinator after `Wait` | Streaming is the channels lesson's subject |

What you never do is `append` to a shared slice, even under a lock, when the order matters: the lock makes it safe and leaves it wrong.

## Bounded parallelism three ways

errgroup with `SetLimit` is one of three shapes Go code uses to say "at most k at a time". The other two are older and still common. Here are all three over the same job, writing `out[i]`:

```go
// withSemaphore: one goroutine per task, acquired before go so that at most
// k exist. No cancellation: every error is collected and joined.
func withSemaphore(ctx context.Context, items []int, k int) ([]int, error) {
	sem := make(chan struct{}, k)
	out := make([]int, len(items))
	errs := make([]error, len(items))
	var wg sync.WaitGroup
	for i, it := range items {
		sem <- struct{}{} // blocks while k tasks are running
		wg.Go(func() {
			defer func() { <-sem }()
			out[i], errs[i] = work(ctx, it)
		})
	}
	wg.Wait()
	return out, errors.Join(errs...)
}

// withWorkerPool: k long-lived goroutines read indices from a channel.
func withWorkerPool(ctx context.Context, items []int, k int) ([]int, error) {
	jobs := make(chan int)
	out := make([]int, len(items))
	errs := make([]error, len(items))
	var wg sync.WaitGroup
	for range k {
		wg.Go(func() {
			for i := range jobs { // ends when jobs is closed
				out[i], errs[i] = work(ctx, items[i])
			}
		})
	}
	for i := range items {
		jobs <- i // blocks until a worker is free
	}
	close(jobs)
	wg.Wait()
	return out, errors.Join(errs...)
}
```

The semaphore version is errgroup's `SetLimit` written by hand, minus the first error and the cancellation, which would take a `context.WithCancelCause` and a `sync.Once` to add: that is, errgroup. Note where the acquire sits. Moved inside the goroutine, as in the opening's habit, it bounds the work but not the goroutines.

To compare them, a program ran each shape with `GOMAXPROCS=4` on this track's machine (Go 1.27.1, a 32-thread Ryzen 9 9950X3D under WSL2, shared with other builds, so each figure is the range over seven runs of the program, each run reporting a median of several repetitions): 200,000 tasks that do almost nothing, to expose the overhead per task; 2,000 tasks that each wait 1 ms like a network call, with a limit of 50 (40 ms is the ideal); and the most goroutines alive at once during that run.

| | errgroup + `SetLimit` | Semaphore channel | Worker pool |
|---|---|---|---|
| Overhead per trivial task | 324 to 712 ns | 332 to 751 ns | 112 to 232 ns |
| Heap allocations per task | 2 | 2 | 0 |
| 2,000 × 1 ms tasks, limit 50 | 46 to 54 ms | 45 to 57 ms | 45 to 53 ms |
| Most goroutines alive at once | 50 to 82 | 50 to 51 | 50 |
| First error and cancellation | Built in | You write it | You write it |
| Results in input order | Index into a slice | Index into a slice | Index into a slice (a results channel gives completion order) |
| Backpressure on the producer | `Go` blocks | The acquire blocks | The send on `jobs` blocks |

Read the rows in order of what they cost you. A goroutine per task costs a few hundred nanoseconds and two small heap allocations; a worker pool reuses its goroutines and pays only a channel hand-off. Against a task that waits a millisecond on the network, the difference is invisible: all three finished the I/O-shaped run in the same time, within the noise. The pool wins only when tasks are so small that scheduling them is the work, and then the better answer is usually to give each goroutine a batch of items rather than one. The goroutine count shows a subtlety in errgroup's bound: a goroutine releases its token before it has finished exiting, so for an instant a new one can exist beside it. The limit is on running functions; the peak of 82 was goroutines on their way out.

### What the community settled on

The Go blog's "Go Concurrency Patterns: Pipelines and cancellation" (2014), section "Bounded parallelism", bounds its `MD5All` example with a fixed number of digester goroutines: a worker pool, the shape most Go engineers first learned. errgroup's own documentation now carries a "Pipeline" example that rewrites that same `MD5All` with a `Group`. The `x/sync/semaphore` package's example, `Example_workerPool`, says that this use of a semaphore "mimics a typical “worker pool” pattern, but without the need to explicitly shut down idle workers when the work is done": goroutines that exist only while they have work cannot be leaked idle. Google's Go style guide, best practices, "Error handling", points at errgroup as "a convenient abstraction for a group of operations that can all fail or be canceled as a group". Go Code Review Comments does not take a position on pools, though its "Synchronous Functions" advice argues for keeping the goroutines inside the call, which all three shapes do.

The settled position, and this course's: **errgroup with `SetLimit` is the default** for "these N independent tasks, at most k at a time, stop on the first failure". It is the shortest, it carries errors and cancellation, and its goroutines cannot outlive the call. Reach for a **worker pool** when the workers own something: a connection, a buffer, a client with its own rate limit, per-worker state that is expensive to create; or when work arrives on a channel for the life of the service rather than as a slice you already have. Reach for **`x/sync/semaphore`** when tasks have different costs: its `Weighted` semaphore lets a task acquire a weight (bytes of memory, rows, a share of a connection pool), honours a context while waiting, and can be shared by every call in the process:

```go
func DecodeAll(ctx context.Context, files []File) error {
	g, ctx := errgroup.WithContext(ctx)
	for _, f := range files {
		weight := min(f.Size, budgetBytes) // a weight above the size would wait forever
		if err := budget.Acquire(ctx, weight); err != nil {
			g.Wait()
			return context.Cause(ctx) // the group's first error, or why the caller gave up
		}
		g.Go(func() error {
			defer budget.Release(weight)
			return decode(ctx, f)
		})
	}
	return g.Wait()
}
```

Two properties of `Weighted` from its source are worth knowing before you rely on it. A request larger than the semaphore's size cannot ever succeed, so `Acquire` waits until the context is done; the `min` above is not decoration. And waiters are served first in, first out: a large request at the head of the queue holds back small ones behind it even when there is room for them, which prevents starving big tasks at the cost of some throughput.

## Unbounded fan-out is a production incident

The shape the limit exists to prevent is one `go` statement per input item, where the input comes from a user:

```go
func unbounded(ctx context.Context, items []int) {
	var wg sync.WaitGroup
	for _, it := range items {
		wg.Go(func() { call(ctx, it) })
	}
	wg.Wait()
}
```

Measured with 20,000 items, each holding a 4 KiB request while it waits 50 ms on a fake downstream, against the same loop under errgroup with `SetLimit(200)`:

```text
bounded   downstream saw    200 calls at once; memory from the OS +   4 MiB; took 5.07s
unbounded downstream saw  16175 calls at once; memory from the OS + 137 MiB; took 120ms
```

The unbounded version is 40 times faster here, and that is the trap: the fake downstream has infinite capacity, and a real one does not. A real one has a connection pool, a file-descriptor limit and its own concurrency ceiling, so 16,000 simultaneous calls turn into connection errors, timeouts and retries that make it worse, and its other clients suffer with you. Your own memory grows with the size of the input, not with your traffic: 137 MiB for 20,000 items is about 7 GiB for a million, sent in by one client to a batch endpoint. The failure is decided by the largest request anyone ever sends, which is why "for each item in the request, `go`" is a review comment every time.

Two consequences a senior reviewer draws. First, a per-call limit is not a per-dependency limit: `SetLimit(8)` in a handler that serves 500 concurrent requests allows 4,000 calls to the profile service. If the downstream's capacity is the constraint, the limit belongs to the dependency: one `semaphore.Weighted` (or one buffered channel) shared by every request, or the downstream client's own connection cap. Second, cap the input too: a batch endpoint that accepts unbounded lists has a memory problem even when it fetches sequentially. The production lesson takes this further, to load shedding when the shared limit is full.

## singleflight: one load for many waiters

A different multiplication problem. A cache entry for a popular key expires, and in the next 50 ms, while the first request reloads it from the database, a thousand other requests miss too and each runs the same query. That is a cache stampede, and Python services usually fix it with a lock per key or a library. Go has `golang.org/x/sync/singleflight`:

```go
// Get runs one load per key at a time; requests that miss while it runs
// wait for it and share its result.
func (c *Cache) Get(ctx context.Context, key string) (string, error) {
	if v, ok := c.lookup(key); ok {
		return v, nil
	}
	v, err, _ := c.group.Do(key, func() (any, error) {
		v, err := loadFromDB(ctx, key)
		if err == nil {
			c.store(key, v)
		}
		return v, err
	})
	if err != nil {
		return "", err
	}
	return v.(string), nil
}
```

```text
without singleflight: 1000 requests, loads run: 1000
with singleflight:    1000 requests, loads run: 1
```

The mechanism is a mutex around a map from key to in-flight call. The first `Do` for a key adds an entry and runs the function itself; a `Do` that finds an entry increments its duplicate count and waits on that call's `WaitGroup`. When the function returns, the entry is deleted and every waiter receives the same value and error. Nothing is cached: singleflight collapses concurrent calls, and a call that starts after the previous one finished runs again. The result is `any`, hence the type assertion, and the third return value reports whether it was shared.

Its sharp edges all follow from one fact: **many callers share one execution.**

- **A shared error.** If the load fails, every waiter gets that error. That is usually right (they would all have failed), but it means one slow, failing query fails a thousand requests at once, and a retry loop around `Get` in each of them sends a thousand retries in the same millisecond.
- **A shared value.** Every waiter receives the same value. A string is immutable; a slice, map or pointer is now shared between a thousand request goroutines, and the first one that modifies it corrupts the others' copy. Return immutable values or copy before mutating.
- **A shared context.** The function runs with whatever context the first caller captured. When that caller's request ends, its context is cancelled, the load fails, and every waiter fails with someone else's cancellation:

```text
Do with the caller's ctx : 100 of 100 callers failed; a patient caller saw: context deadline exceeded (deadline exceeded: true)
DoChan, detached load    : 1 of 100 callers failed; a patient caller saw: <nil> (deadline exceeded: false)
```

The fix has two halves. The shared load must not belong to any one caller: run it on `context.WithoutCancel(ctx)` (Go 1.21; it keeps the context's values, such as a trace ID, and drops its cancellation and deadline), and because it now has no deadline at all, give it its own with `WithTimeout`. And each caller should be able to stop waiting on its own terms, which `Do` cannot offer because it blocks. `DoChan` returns a channel instead, which a caller can `select` on beside its own `ctx.Done()`:

```go
// Get runs the shared load on a context no single caller can cancel, with a
// bound of its own, and lets each caller give up on its own context.
func Get(ctx context.Context, key string) (string, error) {
	ch := group.DoChan(key, func() (any, error) {
		ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 2*time.Second)
		defer cancel()
		return load(ctx, key)
	})
	select {
	case r := <-ch:
		if r.Err != nil {
			return "", r.Err
		}
		return r.Val.(string), nil
	case <-ctx.Done():
		return "", ctx.Err() // this caller stops waiting; the load goes on for the others
	}
}
```

Abandoning the channel leaks nothing: `DoChan` makes it with a buffer of one, so the result is delivered whether or not anyone is still listening. The load's own timeout matters as much as the detachment. Without it, a database that hangs pins the key: every new caller joins the hung call and waits forever.

Two more parts of the API. **`Forget(key)`** removes the in-flight entry, so the next `Do` starts a fresh call instead of joining the current one. Its use is invalidation: after a write to the key, a load that began before the write may return stale data, and `Forget` keeps new readers from joining it. **Panics** are shared too: a panic in the function is re-raised in every caller of `Do`, and with `DoChan`, where there is no caller to raise it in, singleflight deliberately crashes the process rather than leave the waiters blocked. And it is per process: fifty replicas behind a load balancer still run fifty loads; a distributed stampede needs request coalescing at the cache tier or a lease.

## When sequential code is simply better

Fanning out has a fixed cost, and below some task size it is all cost. Eight tasks of measured CPU cost, run in a loop and with one errgroup goroutine each (`GOMAXPROCS=4`):

```text
GOMAXPROCS=4, 8 tasks
task     0s: sequential     416ns  errgroup   3.058µs
task    1µs: sequential   8.887µs  errgroup  18.384µs
task   10µs: sequential  81.748µs  errgroup  74.346µs
task  100µs: sequential 803.669µs  errgroup 304.071µs
```

Below about 10 µs per task the loop wins or ties; at 100 µs the group is 2.6 times faster. A network call is a hundred times longer than the break-even point or more, so fanning out I/O almost always pays. Stay sequential when:

- **The tasks are small and CPU-bound.** Validating eight fields, formatting a hundred rows.
- **Each step needs the previous one's result.** Concurrency cannot shorten a chain of dependencies; it only adds a way to get the order wrong.
- **Everything goes through one serial resource.** Eight queries on one database transaction or connection run one at a time no matter how many goroutines issue them.
- **The order of side effects matters.** Sending emails, applying migrations, appending to a log.
- **You cannot yet say what the limit should be.** Unbounded concurrency is worse than none; a loop is a limit of 1.

## How it fails in production

**A request hangs forever after a partial outage.** Symptom: during an incident in which a dependency returned errors, some requests never complete; after recovery the goroutine count stays high and never falls. Diagnosis: the goroutine profile shows one goroutine per stuck request in `sync.WaitGroup.Wait` and others in `chan send` on an error channel, the opening's first bug. Fix: errgroup, whose `Once` replaces the channel, and a regression test with two failing inputs.

**Memory spikes and a downstream falls over when one customer sends a big batch.** Symptom: an OOM kill or a flood of connection errors to a dependency, correlated with a single large request rather than with traffic. Diagnosis: goroutine count jumps by the batch size; the handler runs one `go` per item. Fix: `SetLimit`, a limit shared across requests for the dependency, and a cap on the batch size at the API.

**One client disconnect fails a hundred requests.** Symptom: bursts of `context canceled` or `context deadline exceeded` errors on a hot cache key, from requests whose own deadlines were far away. Diagnosis: the failing requests all waited in a singleflight `Do` whose function captured another request's context. Fix: run the shared load on `context.WithoutCancel` with its own timeout, and wait with `DoChan` and a `select` on the caller's context.

**A follow-up call fails with `context canceled` after every concurrent call succeeded.** Symptom: an error on a success path that looks as if the client went away, in a function that uses errgroup. Diagnosis: the context from `WithContext` was used after `Wait`, which cancels it. Fix: a distinct name for the group's context, or a smaller function.

## What a reviewer flags

- **A `WaitGroup` plus an error channel plus a mutex.** Fix: `errgroup.WithContext`, which replaces all three.
- **`append` to a shared slice from goroutines.** Fix: pre-size and write `out[i]`, which keeps input order and needs no lock.
- **`go` in a loop over request data, or a group without `SetLimit`.** Fix: `SetLimit`, a shared limit per dependency, and a cap on the input.
- **A semaphore acquired inside the goroutine.** Fix: acquire before `go`, or use `SetLimit`, so the goroutines are bounded too.
- **The group's context used after `Wait`.** Fix: `gctx`, or move the group into its own function.
- **Expensive work in a group function before the first context check.** Fix: return `ctx.Err()` first, since queued tasks still start after a cancellation.
- **`recover` around `Wait`.** It catches nothing with current x/sync. Fix: recover inside the task if a panic must become an error.
- **singleflight with the caller's context inside the function.** Fix: `context.WithoutCancel` plus a timeout, and `DoChan` with a `select`.
- **A shared mutable value returned through singleflight.** Fix: return immutable data or copy it.

## Exercises

Both exercises run their tests in `testing/synctest` bubbles: time is simulated, so a lookup that takes an hour costs nothing, and the tests can count the goroutines your code starts. `golang.org/x/sync` is available.

```exercise
id: prices-fan-out
title: "Fix it: a fan-out that hangs on its second failure"
prompt: |
  `Prices` looks up the price of every SKU concurrently, at most `limit`
  at a time, and is meant to return the prices in the order of `skus`, or
  the first error. It is the hand-rolled shape from the start of this
  lesson, with all four of its bugs: a second failure hangs the call,
  prices come back in the order the lookups finish, a failure does not stop
  the other lookups, and every SKU gets a goroutine up front, however long
  the list.

  Fix it so that `Prices`:

  - returns the prices in the order of `skus`;
  - returns the first error to happen, however many lookups fail;
  - once a lookup has failed, cancels the lookups still running or waiting
    (the lookup function gives up when its context is cancelled);
  - never runs more than `limit` lookups at once, and does not start a
    goroutine for a SKU before that SKU's lookup may run;
  - leaves no goroutine running when it returns.

  You may repair the parts or replace them with `errgroup`
  (`golang.org/x/sync` is available). Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"sync"
    )

    // Prices looks up the price of every SKU, at most limit lookups at a time,
    // and returns the prices in the order of skus, or the first error.
    func Prices(ctx context.Context, skus []string, limit int, lookup func(context.Context, string) (int, error)) ([]int, error) {
    	var (
    		wg     sync.WaitGroup
    		mu     sync.Mutex
    		prices []int
    		errc   = make(chan error, 1)
    		sem    = make(chan struct{}, limit)
    	)
    	for _, sku := range skus {
    		wg.Add(1)
    		go func() {
    			defer wg.Done()
    			sem <- struct{}{}
    			defer func() { <-sem }()
    			p, err := lookup(ctx, sku)
    			if err != nil {
    				errc <- err
    				return
    			}
    			mu.Lock()
    			prices = append(prices, p)
    			mu.Unlock()
    		}()
    	}
    	wg.Wait()
    	close(errc)
    	if err := <-errc; err != nil {
    		return nil, err
    	}
    	return prices, nil
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    	"runtime"
    	"slices"
    	"sync/atomic"
    	"testing"
    	"testing/synctest"
    	"time"
    )

    // Each test runs in a synctest bubble: time is simulated, so an hour-long
    // lookup costs nothing, and the bubble knows every goroutine the code starts.

    // sku describes how the fake price service answers for one SKU.
    type sku struct {
    	after time.Duration // how long the lookup takes
    	price int
    	err   error // returned after the delay, if set
    }

    var (
    	errOutOfStock = errors.New("out of stock")
    	errBadSKU     = errors.New("unknown sku")
    )

    // service is a fake price service. Like a real client, a lookup gives up
    // when its context is cancelled. It records how many lookups ran at once
    // and the most goroutines that were alive during any lookup.
    type service struct {
    	skus           map[string]sku
    	before         int // goroutines alive before Prices was called
    	running, most  atomic.Int32
    	mostGoroutines atomic.Int32
    	cancelled      atomic.Int32
    }

    func (s *service) lookup(ctx context.Context, name string) (int, error) {
    	n := s.running.Add(1)
    	defer s.running.Add(-1)
    	if n > s.most.Load() {
    		s.most.Store(n)
    	}
    	if g := int32(runtime.NumGoroutine() - s.before); g > s.mostGoroutines.Load() {
    		s.mostGoroutines.Store(g)
    	}
    	k := s.skus[name]
    	select {
    	case <-time.After(k.after):
    		return k.price, k.err
    	case <-ctx.Done():
    		s.cancelled.Add(1)
    		return 0, ctx.Err()
    	}
    }

    // call runs Prices and fails the test if it has not returned after a
    // simulated hour.
    func call(t *testing.T, s *service, skus []string, limit int) ([]int, error) {
    	t.Helper()
    	s.before = runtime.NumGoroutine()
    	type result struct {
    		prices []int
    		err    error
    	}
    	done := make(chan result, 1)
    	go func() {
    		p, err := Prices(context.Background(), skus, limit, s.lookup)
    		done <- result{p, err}
    	}()
    	select {
    	case r := <-done:
    		return r.prices, r.err
    	case <-time.After(time.Hour):
    		t.Fatalf("Prices(%q, %d) had not returned after an hour; want it to return once every lookup has finished or given up", skus, limit)
    		return nil, nil
    	}
    }

    func TestReturnsPricesInTheOrderOfSkus(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		s := &service{skus: map[string]sku{
    			"lamp":  {after: 30 * time.Millisecond, price: 40},
    			"chair": {after: 20 * time.Millisecond, price: 75},
    			"desk":  {after: 10 * time.Millisecond, price: 250},
    		}}
    		got, err := call(t, s, []string{"lamp", "chair", "desk"}, 3)
    		if want := []int{40, 75, 250}; err != nil || !slices.Equal(got, want) {
    			t.Errorf("Prices = %v, %v; want %v, nil (in the order of skus, not the order lookups finished)", got, err, want)
    		}
    	})
    }

    func TestReturnsTheErrorOfAFailedLookup(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		s := &service{skus: map[string]sku{
    			"lamp":  {after: 10 * time.Millisecond, price: 40},
    			"chair": {after: 20 * time.Millisecond, err: errOutOfStock},
    		}}
    		got, err := call(t, s, []string{"lamp", "chair"}, 2)
    		if !errors.Is(err, errOutOfStock) {
    			t.Errorf("Prices = %v, %v; want the lookup's error %q", got, err, errOutOfStock)
    		}
    	})
    }

    func TestReturnsTheFirstErrorWhenSeveralLookupsFail(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		s := &service{skus: map[string]sku{
    			"lamp":  {after: 10 * time.Millisecond, price: 40},
    			"chair": {after: 30 * time.Millisecond, err: errOutOfStock},
    			"desk":  {after: 20 * time.Millisecond, err: errBadSKU},
    			"rug":   {after: 25 * time.Millisecond, err: errOutOfStock},
    		}}
    		got, err := call(t, s, []string{"lamp", "chair", "desk", "rug"}, 4)
    		if !errors.Is(err, errBadSKU) {
    			t.Errorf("Prices = %v, %v; want the first error to happen, %q", got, err, errBadSKU)
    		}
    	})
    }

    func TestCancelsTheOtherLookupsAfterAFailure(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		s := &service{skus: map[string]sku{
    			"lamp":  {after: time.Minute, price: 40},
    			"chair": {after: 10 * time.Millisecond, err: errOutOfStock},
    			"desk":  {after: time.Minute, price: 250},
    			"rug":   {after: time.Minute, price: 90},
    		}}
    		start := time.Now()
    		_, err := call(t, s, []string{"lamp", "chair", "desk", "rug"}, 2)
    		if !errors.Is(err, errOutOfStock) {
    			t.Errorf("Prices returned %v; want %q", err, errOutOfStock)
    		}
    		if took := time.Since(start); took > time.Second {
    			t.Errorf("Prices took %v after a lookup failed at 10ms; want the other lookups cancelled so it returns at once", took)
    		}
    	})
    }

    func TestNeverRunsMoreThanLimitLookupsAtOnce(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		s := &service{skus: map[string]sku{}}
    		var skus []string
    		for i := range 20 {
    			name := string(rune('a' + i))
    			s.skus[name] = sku{after: time.Duration(i%3+1) * time.Millisecond, price: i}
    			skus = append(skus, name)
    		}
    		if _, err := call(t, s, skus, 3); err != nil {
    			t.Fatalf("Prices: %v", err)
    		}
    		if n := s.most.Load(); n != 3 {
    			t.Errorf("most lookups running at once: %d, want 3 (the limit)", n)
    		}
    	})
    }

    func TestDoesNotStartAGoroutinePerSkuUpFront(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		s := &service{skus: map[string]sku{}}
    		skus := make([]string, 1000)
    		for i := range skus {
    			skus[i] = "same"
    		}
    		s.skus["same"] = sku{after: time.Millisecond, price: 1}
    		if _, err := call(t, s, skus, 4); err != nil {
    			t.Fatalf("Prices: %v", err)
    		}
    		// The limit, plus the goroutine running Prices, plus room for
    		// goroutines that have finished their lookup and are exiting.
    		if n := s.mostGoroutines.Load(); n > 8 {
    			t.Errorf("most goroutines alive during a lookup: %d, want at most 8 for 1000 SKUs and a limit of 4 (start a goroutine only when it may run)", n)
    		}
    	})
    }

    func TestLeavesNoGoroutinesBehind(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		s := &service{skus: map[string]sku{
    			"lamp":  {after: time.Minute, price: 40},
    			"chair": {after: time.Millisecond, err: errOutOfStock},
    		}}
    		before := runtime.NumGoroutine()
    		call(t, s, []string{"lamp", "chair"}, 2)
    		synctest.Wait()
    		if n := runtime.NumGoroutine() - before; n != 0 {
    			t.Errorf("goroutines still running after Prices returned: %d, want 0", n)
    		}
    	})
    }

    func TestHandlesNoSkus(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		got, err := call(t, &service{}, nil, 4)
    		if len(got) != 0 || err != nil {
    			t.Errorf("Prices(nil) = %v, %v; want [], nil", got, err)
    		}
    	})
    }
hints:
  - "Each bug has a counterpart in one line of errgroup: `WithContext` for the cancellation, `SetLimit` for the bound, `Wait` for the first error."
  - "Pre-size the result slice and let each goroutine write its own index: the order is kept and no lock is needed."
  - "If you keep a semaphore channel instead, acquire it before the `go` statement, not inside the goroutine."
```

```exercise
id: cache-stampede
title: "Fix it: a cache that stampedes its database"
prompt: |
  `Cache.Get` is a read-through cache. When a key is missing, every
  request that misses runs its own load, so 100 concurrent misses on one
  key send 100 identical queries to the database. Make concurrent misses on
  one key share a single load with `golang.org/x/sync/singleflight`, and
  avoid the sharp edges that come with sharing:

  - a caller whose context ends (a client that disconnects) must not fail
    the other callers waiting for the same load;
  - a caller whose context ends stops waiting at once and gets its
    context's error, while the load carries on for the others;
  - a shared load belongs to no single caller, so it gets a deadline of its
    own: `LoadTimeout` after it starts, it gives up with
    `context.DeadlineExceeded` (the loader honours its context);
  - errors are still not cached: the next `Get` after a failure loads again.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"sync"
    	"time"
    )

    // LoadTimeout bounds a load that no caller is waiting on any more.
    const LoadTimeout = 5 * time.Second

    // Cache is a read-through cache in front of a slow loader.
    type Cache struct {
    	load func(ctx context.Context, key string) (string, error)

    	mu sync.Mutex // guards m
    	m  map[string]string
    }

    // NewCache returns an empty cache that loads missing keys with load.
    func NewCache(load func(ctx context.Context, key string) (string, error)) *Cache {
    	return &Cache{load: load, m: make(map[string]string)}
    }

    // Get returns the value for key, loading and caching it on a miss.
    // Errors are not cached.
    func (c *Cache) Get(ctx context.Context, key string) (string, error) {
    	c.mu.Lock()
    	v, ok := c.m[key]
    	c.mu.Unlock()
    	if ok {
    		return v, nil
    	}
    	v, err := c.load(ctx, key)
    	if err != nil {
    		return "", err
    	}
    	c.mu.Lock()
    	c.m[key] = v
    	c.mu.Unlock()
    	return v, nil
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    	"sync"
    	"sync/atomic"
    	"testing"
    	"testing/synctest"
    	"time"
    )

    // Each test runs in a synctest bubble: time is simulated, so a slow load
    // costs nothing and the tests are deterministic.

    var errDown = errors.New("database unavailable")

    // db is a fake database. A load takes after (or forever if hang is set),
    // fails while failing is set, and gives up when its context ends.
    type db struct {
    	loads   atomic.Int32
    	after   time.Duration
    	hang    bool
    	failing atomic.Bool
    }

    func (d *db) load(ctx context.Context, key string) (string, error) {
    	d.loads.Add(1)
    	var answer <-chan time.Time // nil: a hung database never answers
    	if !d.hang {
    		answer = time.After(d.after)
    	}
    	select {
    	case <-answer:
    		if d.failing.Load() {
    			return "", errDown
    		}
    		return "value of " + key, nil
    	case <-ctx.Done():
    		return "", ctx.Err()
    	}
    }

    // getAll calls Get for key from n goroutines at once and returns how many
    // got the right value.
    func getAll(c *Cache, n int, key string) int {
    	var ok atomic.Int32
    	var wg sync.WaitGroup
    	for range n {
    		wg.Go(func() {
    			if v, err := c.Get(context.Background(), key); err == nil && v == "value of "+key {
    				ok.Add(1)
    			}
    		})
    	}
    	wg.Wait()
    	return int(ok.Load())
    }

    func TestServesAHitWithoutLoading(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &db{after: 50 * time.Millisecond}
    		c := NewCache(d.load)
    		c.Get(context.Background(), "user:1")
    		v, err := c.Get(context.Background(), "user:1")
    		if v != "value of user:1" || err != nil {
    			t.Errorf("Get = %q, %v; want %q, nil", v, err, "value of user:1")
    		}
    		if n := d.loads.Load(); n != 1 {
    			t.Errorf("loads for a miss and then a hit: %d, want 1", n)
    		}
    	})
    }

    func TestLoadsOnceForConcurrentMisses(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &db{after: 50 * time.Millisecond}
    		c := NewCache(d.load)
    		if ok := getAll(c, 100, "user:1"); ok != 100 {
    			t.Errorf("callers that got the value: %d, want 100", ok)
    		}
    		if n := d.loads.Load(); n != 1 {
    			t.Errorf("loads for 100 concurrent misses on one key: %d, want 1 (the others should wait for it)", n)
    		}
    	})
    }

    func TestLoadsEachKeyOnItsOwn(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &db{after: 50 * time.Millisecond}
    		c := NewCache(d.load)
    		var wg sync.WaitGroup
    		wg.Go(func() { getAll(c, 10, "user:1") })
    		wg.Go(func() { getAll(c, 10, "user:2") })
    		wg.Wait()
    		if n := d.loads.Load(); n != 2 {
    			t.Errorf("loads for concurrent misses on two keys: %d, want 2", n)
    		}
    	})
    }

    func TestDoesNotCacheAnError(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &db{after: 50 * time.Millisecond}
    		d.failing.Store(true)
    		c := NewCache(d.load)
    		if _, err := c.Get(context.Background(), "user:1"); !errors.Is(err, errDown) {
    			t.Errorf("Get while the database fails: %v, want %q", err, errDown)
    		}
    		d.failing.Store(false)
    		if v, err := c.Get(context.Background(), "user:1"); v != "value of user:1" || err != nil {
    			t.Errorf("Get after the database recovered = %q, %v; want %q, nil", v, err, "value of user:1")
    		}
    	})
    }

    func TestOneCallerGivingUpDoesNotFailTheOthers(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &db{after: 50 * time.Millisecond}
    		c := NewCache(d.load)
    		ctx, cancel := context.WithTimeout(context.Background(), 10*time.Millisecond)
    		defer cancel()
    		go c.Get(ctx, "user:1") // starts the load, then gives up at 10ms
    		time.Sleep(time.Millisecond)
    		if ok := getAll(c, 9, "user:1"); ok != 9 {
    			t.Errorf("patient callers that got the value: %d, want 9 (the impatient caller's deadline is not theirs)", ok)
    		}
    	})
    }

    func TestACallerStopsWaitingWhenItsContextEnds(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &db{after: time.Second}
    		c := NewCache(d.load)
    		var patient sync.WaitGroup
    		patient.Go(func() { c.Get(context.Background(), "user:1") }) // starts the load
    		defer patient.Wait()
    		time.Sleep(time.Millisecond)
    		ctx, cancel := context.WithTimeout(context.Background(), 10*time.Millisecond)
    		defer cancel()
    		start := time.Now()
    		_, err := c.Get(ctx, "user:1")
    		if took := time.Since(start); took != 10*time.Millisecond || !errors.Is(err, context.DeadlineExceeded) {
    			t.Errorf("Get with a 10ms deadline returned %v after %v; want context.DeadlineExceeded after 10ms", err, took)
    		}
    	})
    }

    func TestAHungLoadGivesUpAfterLoadTimeout(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &db{hang: true}
    		c := NewCache(d.load)
    		done := make(chan error, 1)
    		start := time.Now()
    		go func() {
    			_, err := c.Get(context.Background(), "user:1")
    			done <- err
    		}()
    		select {
    		case err := <-done:
    			if took := time.Since(start); took != LoadTimeout || !errors.Is(err, context.DeadlineExceeded) {
    				t.Errorf("Get on a hung database returned %v after %v; want context.DeadlineExceeded after LoadTimeout (%v)", err, took, LoadTimeout)
    			}
    		case <-time.After(time.Hour):
    			t.Fatal("Get on a hung database had not returned after an hour; want the shared load to give up after LoadTimeout")
    		}
    	})
    }
hints:
  - "`singleflight.Group` runs one call per key while it is in flight, and every caller that arrives meanwhile gets the same result."
  - "Which context does the shared load run on? `context.WithoutCancel(ctx)` keeps the values and drops the cancellation; `context.WithTimeout` on top of it gives the load its own deadline."
  - "`Do` blocks until the load finishes. `DoChan` returns a channel you can `select` on next to `ctx.Done()`."
```

## Senior signals

- You recognise the hand-rolled fan-out (a `WaitGroup`, an error channel, a mutex, a semaphore) and can name its bugs before running it: a second error that blocks, completion order, no cancellation, unbounded goroutines.
- You explain errgroup from its 151 lines: a `WaitGroup`, a `Once` for the first error, `WithCancelCause` for the siblings, a buffered channel acquired before `go` for the limit.
- You know the sharp edges: other errors are dropped, the derived context is cancelled by `Wait`, queued tasks still start after cancellation, and with current x/sync a panic in a task ends the process.
- You collect results by index, know why that is race-free under the memory model, and use a lock only when the output's shape is not known in advance.
- You choose between errgroup, a semaphore and a worker pool by what the workers own and what the tasks weigh, not by habit, and you can quote the per-task overhead that makes the choice irrelevant for I/O.
- You treat a fan-out over user input as unbounded until proven otherwise, and you put the limit on the dependency, not on the call.
- You use singleflight for stampedes and detach its load from any single caller's context, with a timeout of its own.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```go
    var g errgroup.Group
    g.Go(func() error {
    	time.Sleep(20 * time.Millisecond)
    	return errors.New("slow failure")
    })
    g.Go(func() error {
    	time.Sleep(10 * time.Millisecond)
    	return errors.New("fast failure")
    })
    g.Go(func() error { return nil })
    fmt.Println(g.Wait())
    ```
  options: ["`slow failure`, the error of the first goroutine started", "`fast failure`, the first error to be returned", "Both messages, joined with a newline", "`<nil>`, the result of the last goroutine"]
  answer: 1
  explanation: >-
    Wait returns the first non-nil error in time, recorded by a sync.Once inside the group; the order in which the goroutines were started does not matter, and later errors are discarded rather than joined. A nil return never overwrites an error. If you need every error, give each goroutine its own slot and use errors.Join.
- q: |-
    What does this print?

    ```go
    g, ctx := errgroup.WithContext(context.Background())
    g.SetLimit(1)
    var ran atomic.Int32
    for i := range 5 {
    	g.Go(func() error {
    		ran.Add(1)
    		if i == 1 {
    			return errors.New("boom")
    		}
    		return ctx.Err()
    	})
    }
    fmt.Println(g.Wait(), ran.Load())
    ```
  options: ["`boom 1`, because the limit lets one task run", "`boom 2`, because the failure stops the loop", "`context canceled 5`, the last error returned", "`boom 5`, because every queued task still starts"]
  answer: 3
  explanation: >-
    The failure cancels ctx, but errgroup does not skip tasks: each later Go waits for the slot and then starts its function, which runs, sees the cancelled context and returns at once. Wait still returns the first error, boom; the later context.Canceled errors are dropped. That is why expensive set-up in a group task should come after a ctx.Err() check.
- q: |-
    With golang.org/x/sync v0.25.0, what happens when `process([]string{"a"})` runs?

    ```go
    func process(items []string) (err error) {
    	defer func() {
    		if r := recover(); r != nil { // never runs: the panic is on another goroutine
    			err = fmt.Errorf("recovered: %v", r)
    		}
    	}()
    	var g errgroup.Group
    	for _, it := range items {
    		g.Go(func() error {
    			var m map[string]int
    			m[it]++ // a nil map: panics
    			return nil
    		})
    	}
    	return g.Wait()
    }
    ```
  options: ["The panic is lost and Wait returns nil", "Wait returns a PanicError that wraps the panic's value", "The process crashes with the panic and its stack", "It returns an error starting `recovered:`, from the deferred recover"]
  answer: 2
  explanation: >-
    The panic happens on the goroutine Go started, and a recover only catches panics on its own goroutine, so the process ends with the panic's stack. x/sync v0.14.0 and v0.15.0 briefly re-raised such panics from Wait, where this recover would have caught them; v0.16.0 removed that because it delayed the crash and hid its stack. Recover inside the task if you want an error.
- q: |-
    A reviewer reads this handler for a batch endpoint. Which change do they ask for first?

    ```go
    g, ctx := errgroup.WithContext(r.Context())
    items := make([]Item, len(req.IDs))
    for i, id := range req.IDs {
    	g.Go(func() error {
    		var err error
    		items[i], err = s.store.Get(ctx, id)
    		return err
    	})
    }
    ```
  options: ["Bound it: `SetLimit` and a cap on the number of ids", "A `WaitGroup` in place of errgroup, to see every error", "A mutex around `items[i]`, since goroutines write to one slice", "`context.Background()` so a disconnect cannot cancel the lookups"]
  answer: 0
  explanation: >-
    The client decides how many goroutines and concurrent store calls this starts; a list of 100,000 ids is 100,000 of each. A limit (and, if the store is shared, a limit per dependency) plus a cap on the input fixes it. Distinct slice elements are distinct variables, so the writes are race-free, and cancelling lookups when the client disconnects is the point of passing r.Context().
- q: |-
    Under load, every time one client disconnects, dozens of other requests for the same key fail with a context error. What should change?

    ```go
    func GetShared(ctx context.Context, key string) (string, error) {
    	v, err, _ := group.Do(key, func() (any, error) {
    		return load(ctx, key)
    	})
    	if err != nil {
    		return "", err
    	}
    	return v.(string), nil
    }
    ```
  options: ["Retry the load whenever the error is `context.Canceled`", "Run the load on `context.WithoutCancel` plus a timeout, and wait with `DoChan`", "Replace singleflight with a mutex held for the whole load", "Call `group.Forget(key)` at the start of every Get"]
  answer: 1
  explanation: >-
    The function runs once with the first caller's context, so that caller's cancellation fails everyone who joined. Detaching the load from any one caller (with its own deadline, so a hung database cannot pin the key) and letting each caller select on its own ctx.Done() fixes both directions. Forget would make every call start its own load, retries turn one failure into a burst, and a mutex serialises callers without sharing results.
```
