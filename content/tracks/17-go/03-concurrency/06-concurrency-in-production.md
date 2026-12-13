---
slug: concurrency-in-production
title: "Concurrency in production: timeouts, backpressure, shutdown and the goroutine dump"
description: Timeouts as a property of the whole system and what each http.Server and http.Client field bounds, backpressure and load shedding measured under overload, rate limiting with x/time/rate, graceful shutdown in the order Kubernetes expects, tickers with jitter, and reading a real goroutine dump from a stuck service down to the line that caused it.
minutes: 55
difficulty: hard
tags: [go, golang, timeouts, backpressure, load-shedding, rate-limiting, graceful-shutdown, kubernetes, goroutine-dump, pprof, concurrency]
---
A Python service in production runs behind gunicorn or uvicorn, and a lot of operational behaviour comes with the process manager: worker timeouts that kill a stuck request, a fixed number of workers that bounds concurrency, a graceful-shutdown sequence on SIGTERM. The first Go service a Python engineer ships replaces all of that with one line:

```go
package main

import (
	"fmt"
	"log"
	"net/http"
	"time"
)

func main() {
	http.HandleFunc("GET /report", func(w http.ResponseWriter, r *http.Request) {
		time.Sleep(2 * time.Second) // builds the report
		fmt.Fprintln(w, "report done")
	})
	log.Fatal(http.ListenAndServe(":8080", nil))
}
```

It compiles, it serves, and it has none of those properties. Every timeout on that server is zero, which means none. Every request gets a goroutine, with no limit. On SIGTERM the process ends at once, and here is what a client in the middle of a two-second request sees when a deploy replaces the instance (the same handler, run on a spare port):

```text
$ curl -sS http://127.0.0.1:47613/report    # SIGTERM arrives half a second in
curl: (52) Empty reply from server
```

None of it shows up in tests. It shows up as a request that never returns because a dependency hung, as an instance that runs out of memory when traffic doubles, as a burst of errors on every deploy, and finally as a service that stops responding while its CPU sits at zero. This lesson is about those four, in that order: timeouts, backpressure, shutdown, and reading a goroutine dump when all else has failed. It is the last lesson of the module, so it leans on all of them: goroutine ownership from [goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes), `select` from [channels and select](/learn/go/concurrency/channels-and-select), deadlines from [context and cancellation](/learn/go/concurrency/context-and-cancellation), limits from [errgroup and bounded parallelism](/learn/go/concurrency/errgroup-and-bounded-parallelism), and locks from [sharing memory safely](/learn/go/concurrency/sharing-memory-safely).

## Timeouts are a property of the system

A timeout is not a setting on one call. It is the answer to "what bounds how long any piece of this request can take?", and the answer has to exist at every layer, because the layer without one is where requests pile up. Three rules carry most of it.

**Every network call has a deadline.** `http.DefaultClient` and every `http.Client{}` you construct without setting `Timeout` will wait forever for a server that accepts the connection and never answers. Measured against such a server, on this track's machine (Go 1.27.1, a 32-thread Ryzen 9 9950X3D under WSL2):

```text
Client{Timeout: 2s}: Get "http://127.0.0.1:39849": context deadline exceeded (Client.Timeout exceeded while awaiting headers) after 2s
DefaultClient: still waiting after 10s, and it will wait forever
```

`Client.Timeout` bounds the whole exchange, connection, redirects and reading the body included. A per-request context deadline (`http.NewRequestWithContext`) bounds one call and is how a request's budget reaches its outgoing calls.

**The server has timeouts of its own.** `http.Server` has four, and the documentation says the same thing about the zero value of each: no timeout.

| Field | What it bounds | Zero value |
|---|---|---|
| `ReadHeaderTimeout` | Reading the request line and headers | Falls back to `ReadTimeout`; if that is zero too, none |
| `ReadTimeout` | Reading the whole request, body included | None |
| `WriteTimeout` | From the end of reading the headers to the end of writing the response | None |
| `IdleTimeout` | Waiting for the next request on a keep-alive connection | Falls back to `ReadTimeout`; if that is zero too, none |

The incident shape for a server with none: clients that connect and send nothing (a slow mobile network, a broken load balancer health check, or a deliberate slowloris attack) each hold a connection, a file descriptor and a goroutine forever. Measured with 1,000 such clients:

```text
ReadHeaderTimeout 0s: server goroutines after 0.5s: 1001, after 2.5s: 1001
ReadHeaderTimeout 1s: server goroutines after 0.5s: 1001, after 2.5s: 1
```

The documentation itself steers you to `ReadHeaderTimeout` over `ReadTimeout`, because a whole-request read deadline cannot tell a large upload from a stuck one; the handler decides how long a body may take. `WriteTimeout` has the same problem in the other direction (it kills streaming responses and long downloads), so set it to the longest response you intend to produce, or leave it to per-handler deadlines. `IdleTimeout` should be longer than the idle timeout of the proxy or load balancer in front of you, so that the proxy closes idle connections first; the other way round, it can send a request on a connection you are closing, and its client gets a 502.

**Budgets shrink down the call chain.** A request that must answer within 800 ms has 800 ms for everything it does; each outgoing call gets a cap, and a cap can only shorten what the request has left, never extend it. `context.WithTimeout` does this for you: the derived deadline is the earlier of the parent's and the new one. `http.TimeoutHandler` is the standard library's way to give a whole handler a budget: it runs the handler with a context that has the deadline, and if the handler has not finished in time, it answers 503 with your message.

```go
func checkout(dbTime time.Duration) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		ctx := r.Context() // carries TimeoutHandler's deadline
		fmt.Printf("  handler   starts with %v left\n", left(ctx))

		authCtx, cancel := context.WithTimeout(ctx, 100*time.Millisecond)
		err := call(authCtx, "auth", 50*time.Millisecond)
		cancel()
		if err != nil {
			http.Error(w, "auth unavailable", http.StatusServiceUnavailable)
			return
		}

		dbCtx, cancel := context.WithTimeout(ctx, 2*time.Second) // a cap above what is left: the earlier deadline wins
		defer cancel()
		if err := call(dbCtx, "database", dbTime); err != nil {
			fmt.Println("  handler sees:", err)
			return // the client already has its 503
		}
		fmt.Fprintln(w, "order placed")
	}
}
```

```text
database takes 200ms:
  handler   starts with 800ms left
  auth      starts with 100ms left
  database  starts with 750ms left
  client gets 200 "order placed\n" after 250ms
database takes 1s:
  handler   starts with 800ms left
  auth      starts with 100ms left
  database  starts with 750ms left
  handler sees: database: context deadline exceeded
  client gets 503 "checkout timed out\n" after 800ms
```

The database call asked for two seconds and got the 750 ms the request had left. Two properties of `TimeoutHandler` from its source matter in practice: it runs your handler on a separate goroutine and buffers the whole response (so it cannot stream, and it does not support `Flusher`), and when it times out it only cancels the context. A handler that ignores its context keeps running after the client has its 503, which is why the context lesson's rule, honour cancellation in every loop and every call, is what makes any of these timeouts real. The deadline does not cross the network by itself, either: `net/http` does not send it to the server you call, so the downstream needs its own (gRPC is the exception: it propagates deadlines in a header).

## Backpressure: what happens when you are full

Every service has a capacity, set by its slowest dependency. Offered more than that, the excess has to go somewhere, and there are only three places:

| When full, you | The caller sees | Good for |
|---|---|---|
| **Block** (an unbuffered or bounded queue, a semaphore without `default`) | Latency that grows with the queue | Internal producers you control: a batch job slows to the pace of its consumer |
| **Shed** (reject at once: 503, `ErrQueueFull`) | A fast, explicit failure it can retry elsewhere or later | Request-serving paths with clients that time out anyway |
| **Degrade** (serve a cheaper answer: a cached value, a partial page) | A worse answer, quickly | Reads where stale or partial is better than nothing |

An unbounded queue is not a fourth option: it is blocking with the bound removed, and it moves the failure from latency to memory. A goroutine per request with no limit is exactly that queue, held in goroutine stacks. To see the difference, a handler whose downstream serves 10 calls at a time at 20 ms each (500 a second) was offered 1,000 requests a second for two seconds, first with no limit and then shedding beyond 20 in flight:

```go
// shedding admits at most cap(sem) requests at a time and answers the rest
// at once with 503, telling the client when to retry.
func shedding(sem chan struct{}, next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		select {
		case sem <- struct{}{}:
			defer func() { <-sem }()
			next(w, r)
		default:
			w.Header().Set("Retry-After", "1")
			http.Error(w, "overloaded, retry later", http.StatusServiceUnavailable)
		}
	}
}
```

```text
no limit:
  served 2000, rejected 0, requests in flight at most 934
  latency of served requests: p50 986ms, p99 1.917s, max 1.935s
shedding beyond 20 in flight:
  served 1087, rejected 913, requests in flight at most 22
  latency of served requests: p50 38ms, p99 42ms, max 47ms
```

Without a limit, every request was eventually served, and that is the trap: the median request waited a second, the queue grew by 500 requests every second the overload lasted, and memory grew with it. With real clients that time out at a second, most of that work would have been done for callers who had already gone, which is how a service at 100% CPU serves almost nothing (goodput collapse). With shedding, half the requests got an immediate 503, and every request that was admitted finished in under 50 ms. Three runs gave the same picture within a few percent.

The semaphore is the same buffered channel as in the errgroup lesson, with `select` and `default` turning "wait for a slot" into "take a slot or refuse". Size it to what the dependency can serve, not to what the server can hold: here 20 admitted against 10 downstream slots still let admitted requests queue for one round (38 ms instead of 20). `Retry-After` tells well-behaved clients when to come back; clients that retry immediately and without limit turn shedding into a retry storm, which is why the client side of this needs backoff and a retry budget.

### Rate limiting with `x/time/rate`

A semaphore bounds how many requests run *at once*. A rate limiter bounds how many start *per second*, which is the right tool when the constraint is a rate: a partner API that allows 100 calls a second, or a per-customer quota. `golang.org/x/time/rate` (from the Go project's `x/` repositories, v0.16.0 here) implements a token bucket: a bucket of `b` tokens refilled at `r` per second, one token per event. It offers three ways to take a token:

```go
	// Allow: for shedding. The burst of 5 passes, the rest are refused.
	lim := rate.NewLimiter(10, 5)
	allowed := 0
	for range 20 {
		if lim.Allow() {
			allowed++
		}
	}
	fmt.Printf("Allow: %d of 20 immediate calls allowed\n", allowed)

	// Wait: for a client that must stay under a partner's rate limit.
	lim = rate.NewLimiter(10, 5)
	for i := range 8 {
		if err := lim.Wait(context.Background()); err != nil {
			panic(err)
		}
		fmt.Printf("Wait: call %d at %3d ms\n", i+1, ms()/10*10)
	}

	// Wait gives up at once if the context ends before a token would arrive.
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	for range 3 {
		lim.Wait(ctx) // drains what is left
	}
	fmt.Println("Wait with 50ms left:", lim.Wait(ctx))

	// Reserve: book a token and decide what to do with the delay.
	lim = rate.NewLimiter(10, 1)
	lim.Allow()
	r := lim.Reserve()
	fmt.Printf("Reserve: OK %v, delay %v\n", r.OK(), r.Delay().Round(10*time.Millisecond))
	r.Cancel() // not going to use it: give the token back
```

```text
Allow: 5 of 20 immediate calls allowed
Wait: call 1 at   0 ms
Wait: call 2 at   0 ms
Wait: call 3 at   0 ms
Wait: call 4 at   0 ms
Wait: call 5 at   0 ms
Wait: call 6 at 100 ms
Wait: call 7 at 200 ms
Wait: call 8 at 300 ms
Wait with 50ms left: rate: Wait(n=1) would exceed context deadline
Reserve: OK true, delay 100ms
```

`Allow` is shedding by rate: use it in a handler to refuse a client over its quota (keep one limiter per client key, in a map behind a mutex, and evict idle ones). `Wait` is blocking by rate: use it in a client that must stay under someone else's limit, and pass a context, because it refuses at once when the deadline would pass before a token arrives instead of sleeping until it fails. `Reserve` is for schedulers that want to know the delay and decide; `Cancel` returns a reservation you will not use. One limiter must be shared by every goroutine that draws on the same budget: fifty workers with fifty limiters of 100 a second are a limiter of 5,000 a second.

## Graceful shutdown

When an orchestrator replaces an instance, the instance gets a signal and some time. A graceful shutdown uses that time to finish what it started and to stop being sent new work, in an order that loses nothing. Kubernetes' documentation for pod termination describes what happens on its side: the pod is marked terminating with a grace period (30 seconds by default); a `preStop` hook runs if there is one; the container's main process gets SIGTERM; and once the grace period has expired, anything still running gets SIGKILL. The detail that shapes the code: the control plane starts removing the pod from the Service's endpoints *at the same time* as the kubelet starts the shutdown, not before. For a few seconds after SIGTERM, load balancers that have not caught up keep sending new requests.

So the order is:

1. **Fail readiness, keep serving.** Report unready so the remaining load balancers stop choosing you, and keep accepting for a few seconds while they catch up. (A `preStop` sleep achieves the same delay from outside the process.)
2. **Stop accepting and drain.** `http.Server.Shutdown` closes the listeners, closes idle connections, and waits for active requests to finish.
3. **Stop background work.** Cancel the workers' context and wait for them: after the server has drained, nothing can enqueue more.
4. **Close dependencies.** The database pool, the message producer, the log flusher: last, because everything above may still use them.

All of it inside a deadline shorter than the grace period, so that a stuck request costs you a forced close rather than a SIGKILL halfway through flushing.

```go
func run(addr string) error {
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM, os.Interrupt)
	defer stop()

	var ready atomic.Bool
	srv := &http.Server{
		Addr:              addr,
		Handler:           routes(&ready),
		ReadHeaderTimeout: 5 * time.Second,
		IdleTimeout:       60 * time.Second,
	}

	workerCtx, stopWorker := context.WithCancel(context.Background())
	defer stopWorker() // on every return path; calling it again is harmless
	var workers sync.WaitGroup
	workers.Go(func() { flush(workerCtx) })

	serveErr := make(chan error, 1)
	go func() { serveErr <- srv.ListenAndServe() }()
	ready.Store(true)
	logf("serving on %s", addr)

	select {
	case err := <-serveErr: // failed to start: nothing to drain
		stopWorker()
		workers.Wait()
		return err
	case <-ctx.Done():
	}
	stop() // a second SIGTERM or Ctrl-C now kills the process at once
	logf("SIGTERM: readiness now fails; still serving while the load balancer catches up")

	// 1. Fail readiness and keep serving for a while: endpoints are removed
	//    at the same time as the signal is sent, not before.
	ready.Store(false)
	time.Sleep(1 * time.Second)

	// 2. Stop accepting, close idle connections, wait for in-flight requests.
	//    A fresh context: ctx is already cancelled.
	shutdownCtx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	logf("shutdown: closing listeners, waiting for in-flight requests")
	if err := srv.Shutdown(shutdownCtx); err != nil {
		logf("shutdown: %v; closing the remaining connections", err)
		srv.Close()
	}
	if err := <-serveErr; !errors.Is(err, http.ErrServerClosed) {
		return err
	}
	logf("shutdown: server drained")

	// 3. Stop background work, now that no handler can enqueue more.
	stopWorker()
	workers.Wait()

	// 4. Close dependencies last: a database pool, a message producer.
	logf("dependencies closed; exiting")
	return nil
}
```

With a two-second request in flight and SIGTERM half a second into it:

```text
 0.00s  serving on 127.0.0.1:47613
 0.51s  report: started
 1.00s  SIGTERM: readiness now fails; still serving while the load balancer catches up
client during drain, readyz: shutting down
 [HTTP 503]
 2.00s  shutdown: closing listeners, waiting for in-flight requests
 2.51s  report: finished
client: report done
client:  [HTTP 200]
 2.55s  shutdown: server drained
 2.55s  worker: flushed the last batch and stopped
 2.55s  dependencies closed; exiting
exit status 0
```

The request finished, readiness failed while the server still served, and each stage started only after the one before it ended. Four details in the code are where shutdowns usually go wrong:

- **`signal.NotifyContext`** turns SIGTERM into a cancelled context. Calling `stop()` once it has fired restores the default behaviour, so a second Ctrl-C kills a shutdown that is taking too long instead of being swallowed.
- **`Shutdown` gets a fresh context.** The one from `NotifyContext` is already cancelled, and `Shutdown` returns its context's error as soon as that context is done, so passing it drains nothing. The quiz shows what that does to an in-flight request.
- **`ListenAndServe` returns `ErrServerClosed` as soon as `Shutdown` starts**, not when it finishes. The documentation says to make sure the program waits for `Shutdown` to return instead. A `main` that returns when `ListenAndServe` does exits in the middle of the drain.
- **What `Shutdown` does not wait for.** Its documentation is explicit: it does not close or wait for hijacked connections such as WebSockets (register a notification with `RegisterOnShutdown` and track them yourself), and it knows nothing about goroutines your handlers started. Work a handler hands to a background goroutine is invisible to it, which is why stage 3 exists and why the second exercise asks you to build a drain for exactly that kind of worker.

## Tickers and timers in long-running loops

Periodic work in a service is a loop around a timer, with a context to stop it (the pattern from the goroutine lifetimes lesson). Three facts about timers changed recently or are easy to get wrong.

**Go 1.23 made timer channels synchronous.** Before 1.23 a timer's channel had a buffer of one, so after `Stop` or `Reset` a stale tick could still be waiting in it, and the only safe `Reset` was a stop-and-drain dance. Since 1.23 the channel is unbuffered and the `time` documentation guarantees that no value from before a `Reset` can be received after it. Go 1.27 removed the `asynctimerchan` setting that could restore the old behaviour, so on this toolchain the drain dance is dead code. Go 1.23 also lets the garbage collector recover unstopped, unreferenced timers and tickers, as the first lesson of this module showed.

**`time.AfterFunc` runs a function on its own goroutine** when the timer fires, without a loop or a channel. It suits one-off deferred actions (expire a reservation, cancel a hedged request). Its `Stop` prevents a call that has not started, but the documentation of `Stop` says it does not wait for one that has: if the function may still be running, coordinate with it yourself.

**Synchronised tickers make a thundering herd.** A deploy starts a thousand replicas within seconds of each other, each refreshing a shared cache every 60 seconds, and from then on they refresh together. A simulation of 1,000 replicas over ten minutes, counting refreshes in the busiest single second:

```text
busiest second, fixed 60s ticker:  1000
busiest second, 60s ± 10% jitter: 106
busiest second, 60s ± 50% jitter: 35
```

With a fixed ticker, the cache's backend sees all thousand refreshes in the same second, every minute, forever. Drawing each wait afresh with a little jitter spreads them out within a few cycles. That means a timer reset with a new random duration each time, not a ticker:

```go
// jittered returns d plus or minus up to frac of d, uniformly.
func jittered(d time.Duration, frac float64) time.Duration {
	return time.Duration(float64(d) * (1 + frac*(2*rand.Float64()-1)))
}

// refreshLoop calls refresh about every period until ctx is cancelled. Each
// wait is drawn afresh, so replicas that start together drift apart.
func refreshLoop(ctx context.Context, period time.Duration, refresh func()) {
	t := time.NewTimer(jittered(period, 0.1))
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			refresh()
			t.Reset(jittered(period, 0.1))
		}
	}
}

```

The same reasoning applies to retries (exponential backoff with jitter), cron-style jobs across a fleet (offset each replica), and cache expiry (add a random fraction to each entry's lifetime, so entries written together do not expire together).

## Reading a goroutine dump

When a Go service stops responding and its CPU is idle, the program is not computing; it is waiting, and the goroutine dump says on what. There are three ways to get one:

- **`SIGQUIT`** (`kill -QUIT <pid>`, or Ctrl-\ in a terminal) makes the runtime print every goroutine's stack to standard error and exit with status 2. It needs no code, and it kills the process, so it is the last thing you do to a stuck instance.
- **`/debug/pprof/goroutine?debug=2`**, from importing `net/http/pprof` on an internal port, prints the same full dump without stopping anything; `?debug=1` groups identical stacks and counts them, which is where to start on a service with thousands of goroutines.
- **`/debug/pprof/goroutineleak`** (Go 1.27), the leak profile from the first lesson, which lists only goroutines it can prove are blocked forever.

Here is a service that stops responding. A price cache refreshes itself when its data is a minute old, holding its lock while it does, through `http.Get`:

```go
// Get returns the cached prices, refreshing them first when they are more
// than a minute old.
func (c *PriceCache) Get() (string, error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if time.Since(c.fetched) < time.Minute {
		return c.prices, nil
	}
	resp, err := http.Get(c.url) // http.DefaultClient: no timeout, under the lock
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	b, err := io.ReadAll(resp.Body)
	if err != nil {
		return "", err
	}
	c.prices, c.fetched = string(b), time.Now()
	return c.prices, nil
}
```

The dependency accepts the connection and never answers. The service was sent 50 requests and the dumps were taken a few minutes later. Start with the grouped profile:

```text
goroutine profile: total 57
50 @ 0x48c20a 0x466372 0x466349 0x48d5e5 0x49a81a 0x6b41bb 0x6b41b3 0x6b41a0 0x6b4965 0x65d6c9 0x65f24f 0x67c4ee 0x65bd3c 0x4930e1
#	0x48d5e4	internal/sync.runtime_SemacquireMutex+0x24	/…/go/src/runtime/sema.go:95
#	0x49a819	internal/sync.(*Mutex).lockSlow+0x159		/…/go/src/internal/sync/mutex.go:149
#	0x6b41ba	internal/sync.(*Mutex).Lock+0x5a		/…/go/src/internal/sync/mutex.go:70
#	0x6b41b2	sync.(*Mutex).Lock+0x52				/…/go/src/sync/mutex.go:46
#	0x6b419f	main.(*PriceCache).Get+0x3f			/…/stuck.go:30
#	0x6b4965	main.main.func1+0x24				/…/stuck.go:70
…
```

Fifty of 57 goroutines share one stack: every request is waiting to lock the cache at `stuck.go:30`. That is the symptom, not the cause. The cause is whoever holds the lock, and the full dump finds it. In `debug=2` each goroutine has a header with its state, and the states sorted by count read:

```text
     50 [sync.Mutex.Lock, 3 minutes]:
      2 [select, 3 minutes]:
      2 [IO wait, 3 minutes]:
      1 [running]:
      1 [runnable]:
      1 [IO wait]:
```

One of the two `select` goroutines is in `PriceCache.Get` too, at a different line:

```text
goroutine 273 [select, 3 minutes]:
net/http.(*persistConn).roundTrip(0x1fbc9793edc0, 0x1fbc978f7270)
	/…/go/src/net/http/transport.go:3069 +0x84b
…
net/http.Get(...)
	/…/go/src/net/http/client.go:460
main.(*PriceCache).Get(0x1fbc9769a080)
	/…/stuck.go:35 +0xd5
main.main.func1({0xa6ed58, 0x1fbc976bc1e0}, 0x0?)
	/…/stuck.go:70 +0x25
```

and every waiter is parked on the same mutex:

```text
goroutine 272 [sync.Mutex.Lock, 3 minutes]:
internal/sync.runtime_SemacquireMutex(0x1fbc9772c01c?, 0x6?, 0x0?)
	/…/go/src/runtime/sema.go:95 +0x25
internal/sync.(*Mutex).lockSlow(0x1fbc9769a090)
…
```

Walk it to the bug. Goroutine 273 is inside `Get` at line 35, past the `Lock` on line 30, so it holds the lock; it has been waiting three minutes in an HTTP round trip that will never end, because `http.Get` uses `DefaultClient`, which has no timeout. The fifty others want the same lock: the mutex address in their `lockSlow` frame, `0x…090`, is the cache at `0x…080` plus 16 bytes, the size of the `url` string field in front of `mu`. One missing timeout plus one lock held across I/O took down every request. The fixes are the two rules from this module: a client with a timeout (or a context deadline), and no network call under a lock (refresh outside it, or in the background, and let readers keep the stale prices meanwhile).

What the leak profile said about the same process is worth knowing: `goroutineleak profile: total 0`. None of these goroutines is provably stuck, because the one holding the mutex is waiting on the network, which might, as far as the runtime can tell, answer at any moment. The leak profile finds abandoned goroutines; a hang behind I/O needs the full dump.

Three more things to read in a dump:

- **The states.** `chan receive` and `chan send`: parked on a channel operation (`(nil chan)` when the channel is nil, which never completes). `select`: parked in a `select` with no ready case. `IO wait`: a network read or write parked in the netpoller. `sync.Mutex.Lock`, `sync.RWMutex.RLock`, `sync.WaitGroup.Wait`, `sync.Cond.Wait`: waiting on that primitive; older Go versions, and other runtime semaphores, show `semacquire` instead. `sleep`: in `time.Sleep`. `running` and `runnable`: on a CPU or ready for one, which in an idle, hung service is usually only the goroutine writing the dump.
- **The minutes.** `3 minutes` is how long the goroutine has been blocked, roughly. The runtime stamps a goroutine's blocked-since time when a garbage collection first sees it blocked, so the figure is a lower bound, and it is absent until a collection has run: the same program dumped after 70 seconds of idling showed no minutes at all. Long-blocked goroutines in a request path are the suspects; minutes on an accept loop or a ticker are normal.
- **`created by`.** The last frame names the function that started the goroutine and in which goroutine. Together with the grouping it answers the first lesson's question, who owns this, for every goroutine in the process.

### A field guide

| Symptom | What the dump shows | Usual cause |
|---|---|---|
| Hung, CPU idle; `fatal error: all goroutines are asleep - deadlock!` in a command-line tool | Every goroutine in `chan receive`, `chan send` or a lock | A deadlock: a cycle of waits, or a send nobody receives |
| Hung, CPU idle, in a server (no fatal error: something is always running) | Many goroutines in `sync.Mutex.Lock` on one lock; one holder in `IO wait` or `select` inside a network call | A lock held across I/O with no timeout |
| Memory and goroutine count climb for days | One `debug=1` group that grows: thousands at the same `chan send` or `chan receive` line | Leaked goroutines: a send nobody receives, a missing `close`; the leak profile confirms |
| Latency high, CPU low, throughput flat | Many goroutines in `sync.Mutex.Lock` or `sync.RWMutex.RLock`, holders running briefly | Lock contention: a critical section too long or too hot |
| Requests hang only under load | Many goroutines in `chan send` on one unbuffered channel, its receiver busy or gone | A blocked unbuffered send: a consumer slower than its producers, with no bound or shedding |
| Requests hang after a dependency incident | Thousands in `IO wait` under `net.(*conn).Read` from one client | A client with no timeout |

## How it fails in production

**Every deploy causes a burst of 502s.** Symptom: errors at the load balancer for a few seconds per instance replaced. Diagnosis: the service exits on SIGTERM without draining, or drains before the load balancer has stopped routing to it. Fix: fail readiness first, wait, then `Shutdown` with a deadline below the grace period, and wait for it in `main`.

**One slow dependency takes the whole service down.** Symptom: all endpoints time out, including those that never call the slow dependency; CPU low. Diagnosis: the goroutine dump shows thousands in `IO wait` on that dependency or in a lock its caller holds; the client has no timeout and nothing bounds concurrent calls. Fix: a client timeout, a per-dependency concurrency limit that sheds, and no lock held across the call.

**Memory climbs during a traffic spike and the instance is OOM-killed.** Symptom: the kill happens at peak load, not gradually; goroutine count tracks in-flight requests into the tens of thousands. Diagnosis: no limit on concurrent requests, so overload became a queue held in goroutines. Fix: shed beyond a measured limit with a 503 and `Retry-After`; clients retry with backoff.

**A shared cache's backend falls over every minute, on the minute.** Symptom: periodic latency spikes on a dependency, aligned across all replicas. Diagnosis: every replica refreshes on a fixed ticker started at deploy time. Fix: jitter each interval.

## What a reviewer flags

- **`http.ListenAndServe` or `&http.Server{}` with no timeouts.** Fix: `ReadHeaderTimeout` and `IdleTimeout` at least, per-handler deadlines for the rest.
- **`http.DefaultClient`, `http.Get`, or a `Client` without `Timeout` in a service.** Fix: one shared client with a timeout, and request contexts with deadlines.
- **A handler that starts work with no limit.** Fix: a semaphore with `default` and a 503, sized to the dependency.
- **Retries without backoff, jitter or a budget.** Fix: all three, or no retries.
- **`log.Fatal(srv.ListenAndServe())` as the whole of `main`.** Fix: `signal.NotifyContext`, readiness, `Shutdown` with a fresh deadline context, wait for it.
- **The signal context passed to `Shutdown`.** Fix: `context.WithTimeout(context.Background(), …)`.
- **Background goroutines that `Shutdown` cannot see.** Fix: stop and wait for them after the server drains.
- **A fixed ticker in code that runs on many replicas.** Fix: a timer reset with jitter.
- **A Stop-and-drain dance around `Timer.Reset`.** It is dead code since Go 1.23. Fix: call `Reset`.

## Try it locally

The exercises below run in a single-processor sandbox with no sockets and no signals, so the goroutine dump and the shutdown sequence are for your machine. Take any service of yours, import `net/http/pprof` and serve `http.DefaultServeMux` on an internal port (6060 below), make it hang (a handler that locks a mutex and then calls a server that never answers will do), and run:

```text
$ curl -s 'localhost:6060/debug/pprof/goroutine?debug=1' | head -20    # grouped: find the big group
$ curl -s 'localhost:6060/debug/pprof/goroutine?debug=2' | grep '^goroutine' | sed 's/goroutine [0-9]* //' | sort | uniq -c | sort -rn
$ curl -s 'localhost:6060/debug/pprof/goroutineleak?debug=1' | head  # what is provably stuck
$ kill -QUIT <pid>                                                     # full dump to stderr, exit status 2
```

You should see what this lesson showed: one large group in the `debug=1` profile, its state and minutes in the `debug=2` headers, and a `goroutineleak` total of 0 when the hang is behind I/O. For shutdown, run a server with a slow endpoint, `curl` it, and send `kill -TERM` while the request is in flight: with the habit's `log.Fatal` the client sees `Empty reply from server`; with the ordered shutdown it gets its answer and the process exits 0.

## Exercises

Both exercises run in `testing/synctest` bubbles, so a two-second downstream or an hour-long send costs nothing, and handlers are called directly with `httptest.NewRecorder`. One is the load shedding from this lesson; the other is the drain stage of a graceful shutdown, for a worker pool that `http.Server.Shutdown` would never see.

```exercise
id: shed-load
title: "Fix it: a handler that queues every request"
prompt: |
  `NewReportHandler` builds reports with a downstream service that can
  only take a few requests at a time. It takes a `limit` and ignores it:
  every request calls `build` at once, so under a burst the downstream
  gets all of them and every client waits behind every other.

  Make the handler shed load:

  - at most `limit` requests may be building a report at the same time;
  - a request that arrives while `limit` are in progress is answered at
    once with `503 Service Unavailable` and the header `Retry-After: 1`,
    without calling `build` and without waiting for a slot;
  - a request gives its slot back when it finishes, whether `build`
    succeeded or failed (a failure is still answered with 502).

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"fmt"
    	"net/http"
    )

    // NewReportHandler serves the report named by the id query parameter,
    // built by build, which calls a slow downstream service. At most limit
    // requests may be building a report at once.
    func NewReportHandler(limit int, build func(ctx context.Context, id string) (string, error)) http.Handler {
    	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
    		report, err := build(r.Context(), r.URL.Query().Get("id"))
    		if err != nil {
    			http.Error(w, "report failed", http.StatusBadGateway)
    			return
    		}
    		fmt.Fprint(w, report)
    	})
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    	"net/http"
    	"net/http/httptest"
    	"sync"
    	"sync/atomic"
    	"testing"
    	"testing/synctest"
    	"time"
    )

    // Each test runs in a synctest bubble: time is simulated, so a report that
    // takes a second costs nothing, and synctest.Wait lets every request
    // goroutine get as far as it can before the test looks.

    // downstream is a fake report service: each build takes `after` and fails
    // if failing is set. It records how many builds ran and how many at once.
    type downstream struct {
    	after         time.Duration
    	failing       atomic.Bool
    	calls         atomic.Int32
    	running, most atomic.Int32
    }

    func (d *downstream) build(ctx context.Context, id string) (string, error) {
    	d.calls.Add(1)
    	if n := d.running.Add(1); n > d.most.Load() {
    		d.most.Store(n)
    	}
    	defer d.running.Add(-1)
    	select {
    	case <-time.After(d.after):
    	case <-ctx.Done():
    		return "", ctx.Err()
    	}
    	if d.failing.Load() {
    		return "", errors.New("downstream unavailable")
    	}
    	return "report " + id, nil
    }

    type result struct {
    	code       int
    	retryAfter string
    	body       string
    	took       time.Duration
    }

    // burst sends n requests at once and returns their results once all have
    // been answered.
    func burst(h http.Handler, n int) []result {
    	results := make([]result, n)
    	var wg sync.WaitGroup
    	for i := range n {
    		wg.Go(func() {
    			start := time.Now()
    			rec := httptest.NewRecorder()
    			h.ServeHTTP(rec, httptest.NewRequest("GET", "/report?id=q3", nil))
    			results[i] = result{rec.Code, rec.Header().Get("Retry-After"), rec.Body.String(), time.Since(start)}
    		})
    	}
    	wg.Wait()
    	return results
    }

    func count(rs []result, code int) int {
    	n := 0
    	for _, r := range rs {
    		if r.code == code {
    			n++
    		}
    	}
    	return n
    }

    func TestServesAReport(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &downstream{after: time.Second}
    		r := burst(NewReportHandler(3, d.build), 1)[0]
    		if r.code != http.StatusOK || r.body != "report q3" {
    			t.Errorf("GET /report?id=q3 = %d %q, want 200 %q", r.code, r.body, "report q3")
    		}
    	})
    }

    func TestReportsADownstreamFailureAs502(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &downstream{after: time.Second}
    		d.failing.Store(true)
    		if r := burst(NewReportHandler(3, d.build), 1)[0]; r.code != http.StatusBadGateway {
    			t.Errorf("status when the downstream fails = %d, want 502", r.code)
    		}
    	})
    }

    func TestRejectsRequestsBeyondTheLimitWith503(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &downstream{after: time.Second}
    		rs := burst(NewReportHandler(3, d.build), 10)
    		if ok, busy := count(rs, http.StatusOK), count(rs, http.StatusServiceUnavailable); ok != 3 || busy != 7 {
    			t.Errorf("10 requests at once with a limit of 3: %d got 200 and %d got 503; want 3 and 7", ok, busy)
    		}
    	})
    }

    func TestRejectsAtOnceInsteadOfQueueing(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &downstream{after: time.Second}
    		for _, r := range burst(NewReportHandler(3, d.build), 10) {
    			if r.code == http.StatusServiceUnavailable && r.took != 0 {
    				t.Errorf("a rejected request took %v; want an immediate 503, not one after waiting", r.took)
    			}
    		}
    	})
    }

    func TestTellsRejectedClientsWhenToRetry(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &downstream{after: time.Second}
    		for _, r := range burst(NewReportHandler(1, d.build), 2) {
    			if r.code == http.StatusServiceUnavailable && r.retryAfter != "1" {
    				t.Errorf("503 with Retry-After %q, want %q", r.retryAfter, "1")
    			}
    		}
    	})
    }

    func TestNeverBuildsMoreThanLimitAtOnce(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &downstream{after: time.Second}
    		burst(NewReportHandler(3, d.build), 10)
    		if most, calls := d.most.Load(), d.calls.Load(); most != 3 || calls != 3 {
    			t.Errorf("builds at once: %d, builds in total: %d; want 3 and 3 (a rejected request must not call build)", most, calls)
    		}
    	})
    }

    func TestAcceptsAgainOnceRequestsFinish(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &downstream{after: time.Second}
    		h := NewReportHandler(3, d.build)
    		burst(h, 3)
    		if ok := count(burst(h, 3), http.StatusOK); ok != 3 {
    			t.Errorf("a second burst of 3 after the first finished: %d got 200, want 3", ok)
    		}
    	})
    }

    func TestFreesTheSlotOfAFailedRequest(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		d := &downstream{after: time.Second}
    		h := NewReportHandler(1, d.build)
    		d.failing.Store(true)
    		burst(h, 1)
    		d.failing.Store(false)
    		if r := burst(h, 1)[0]; r.code != http.StatusOK {
    			t.Errorf("status after an earlier request failed = %d, want 200 (a failed request must give its slot back)", r.code)
    		}
    	})
    }
hints:
  - "A buffered channel with `limit` slots is a semaphore: sending takes a slot, receiving gives it back."
  - "`select` with a `default` case turns \"wait for a slot\" into \"take a slot or refuse\"."
  - "Release the slot with `defer` right after taking it, so every return path gives it back."
```

```exercise
id: drain-mailer
title: "Fix it: a shutdown that loses the mail"
prompt: |
  `Mailer` sends messages in the background with a few workers. Its
  `Shutdown` is meant to be the drain stage of a graceful shutdown, as
  its doc comment says, but it cancels the workers' context: sends in
  progress are interrupted, messages still queued are dropped, and it
  returns at once.

  Make `Shutdown` do what its doc comment promises:

  - stop accepting: once Shutdown has begun, `Enqueue` returns `ErrClosed`
    (and must never panic);
  - drain: every message already queued or being sent is sent, without
    interrupting sends in progress, and Shutdown returns nil once the
    workers have finished;
  - respect the deadline: if `ctx` ends first, cancel the sends still
    running, wait for the workers to return, and return `ctx.Err()`;
  - calling Shutdown a second time is safe.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    	"sync"
    )

    var (
    	ErrClosed    = errors.New("mailer: shutting down")
    	ErrQueueFull = errors.New("mailer: queue full")
    )

    type Message struct{ To, Body string }

    // Mailer sends messages in the background with a fixed number of workers.
    type Mailer struct {
    	send   func(context.Context, Message) error
    	queue  chan Message
    	ctx    context.Context
    	cancel context.CancelFunc
    	wg     sync.WaitGroup
    }

    // NewMailer starts workers that send queued messages with send.
    func NewMailer(workers int, send func(context.Context, Message) error) *Mailer {
    	ctx, cancel := context.WithCancel(context.Background())
    	m := &Mailer{send: send, queue: make(chan Message, 100), ctx: ctx, cancel: cancel}
    	for range workers {
    		m.wg.Go(m.work)
    	}
    	return m
    }

    func (m *Mailer) work() {
    	for {
    		select {
    		case <-m.ctx.Done():
    			return
    		case msg := <-m.queue:
    			m.send(m.ctx, msg) // a failed send is the sender's to log and retry
    		}
    	}
    }

    // Enqueue queues msg for sending. It returns ErrQueueFull when the queue is
    // full and ErrClosed once Shutdown has been called.
    func (m *Mailer) Enqueue(msg Message) error {
    	if m.ctx.Err() != nil {
    		return ErrClosed
    	}
    	select {
    	case m.queue <- msg:
    		return nil
    	default:
    		return ErrQueueFull
    	}
    }

    // Shutdown stops accepting messages, sends every message already queued or
    // being sent, and returns nil once the workers have finished. If ctx ends
    // first, it cancels the sends still running, waits for the workers to
    // return, and returns ctx's error.
    func (m *Mailer) Shutdown(ctx context.Context) error {
    	m.cancel()
    	m.wg.Wait()
    	return nil
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    	"fmt"
    	"runtime"
    	"sync/atomic"
    	"testing"
    	"testing/synctest"
    	"time"
    )

    // Each test runs in a synctest bubble: time is simulated, so a send that
    // takes an hour costs nothing, and the bubble knows every goroutine the
    // Mailer starts.

    // smtp is a fake mail server: a send takes `after` and gives up if its
    // context is cancelled. It counts sends that finished and sends cancelled.
    type smtp struct {
    	after     time.Duration
    	sent      atomic.Int32
    	cancelled atomic.Int32
    }

    func (s *smtp) send(ctx context.Context, m Message) error {
    	select {
    	case <-time.After(s.after):
    		s.sent.Add(1)
    		return nil
    	case <-ctx.Done():
    		s.cancelled.Add(1)
    		return ctx.Err()
    	}
    }

    func enqueue(t *testing.T, m *Mailer, n int) {
    	t.Helper()
    	for i := range n {
    		if err := m.Enqueue(Message{To: fmt.Sprintf("user%d@example.com", i), Body: "hi"}); err != nil {
    			t.Fatalf("Enqueue #%d: %v", i, err)
    		}
    	}
    }

    // shutdown calls Shutdown with a deadline of d and returns how long it took
    // and its error.
    func shutdown(m *Mailer, d time.Duration) (time.Duration, error) {
    	ctx, cancel := context.WithTimeout(context.Background(), d)
    	defer cancel()
    	start := time.Now()
    	err := m.Shutdown(ctx)
    	return time.Since(start), err
    }

    func TestSendsEnqueuedMessages(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		s := &smtp{after: time.Second}
    		m := NewMailer(2, s.send)
    		enqueue(t, m, 4)
    		time.Sleep(3 * time.Second)
    		if n := s.sent.Load(); n != 4 {
    			t.Errorf("messages sent after 3s by 2 workers at 1s each: %d, want 4", n)
    		}
    		shutdown(m, time.Minute)
    	})
    }

    func TestShutdownLetsSendsInProgressFinish(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		s := &smtp{after: 2 * time.Second}
    		m := NewMailer(2, s.send)
    		enqueue(t, m, 2)
    		time.Sleep(500 * time.Millisecond) // both sends are half done
    		took, err := shutdown(m, time.Minute)
    		if err != nil || s.sent.Load() != 2 || s.cancelled.Load() != 0 {
    			t.Errorf("Shutdown during two sends = %v; sent %d, cancelled %d; want nil, 2 sent, 0 cancelled", err, s.sent.Load(), s.cancelled.Load())
    		}
    		if took != 1500*time.Millisecond {
    			t.Errorf("Shutdown took %v; want 1.5s, until the sends in progress finished", took)
    		}
    	})
    }

    func TestShutdownSendsWhatIsAlreadyQueued(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		s := &smtp{after: time.Second}
    		m := NewMailer(1, s.send)
    		enqueue(t, m, 5)
    		took, err := shutdown(m, time.Minute)
    		if err != nil || s.sent.Load() != 5 {
    			t.Errorf("Shutdown with 5 queued = %v, sent %d; want nil, 5 sent", err, s.sent.Load())
    		}
    		if took != 5*time.Second {
    			t.Errorf("Shutdown took %v; want 5s, one worker sending 5 messages", took)
    		}
    	})
    }

    func TestRejectsMessagesOnceShutdownHasBegun(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		s := &smtp{after: time.Second}
    		m := NewMailer(1, s.send)
    		enqueue(t, m, 3)
    		done := make(chan struct{})
    		go func() {
    			shutdown(m, time.Minute)
    			close(done)
    		}()
    		synctest.Wait() // Shutdown has begun and is draining
    		if err := m.Enqueue(Message{To: "late@example.com"}); !errors.Is(err, ErrClosed) {
    			t.Errorf("Enqueue during Shutdown = %v, want ErrClosed", err)
    		}
    		<-done
    		if n := s.sent.Load(); n != 3 {
    			t.Errorf("messages sent: %d, want the 3 queued before Shutdown", n)
    		}
    	})
    }

    func TestShutdownGivesUpAtItsDeadline(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		s := &smtp{after: time.Hour}
    		m := NewMailer(2, s.send)
    		enqueue(t, m, 4)
    		time.Sleep(time.Second)
    		took, err := shutdown(m, 3*time.Second)
    		if !errors.Is(err, context.DeadlineExceeded) || took != 3*time.Second {
    			t.Errorf("Shutdown with hour-long sends and a 3s deadline = %v after %v; want context.DeadlineExceeded after 3s", err, took)
    		}
    		if n := s.cancelled.Load(); n < 2 {
    			t.Errorf("sends cancelled when the deadline passed: %d, want at least the 2 in progress", n)
    		}
    		synctest.Wait()
    		if n := runtime.NumGoroutine() - before; n != 0 {
    			t.Errorf("goroutines still running after Shutdown returned: %d, want 0", n)
    		}
    	})
    }

    func TestShutdownCanBeCalledTwice(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		s := &smtp{after: time.Second}
    		m := NewMailer(1, s.send)
    		enqueue(t, m, 1)
    		if _, err := shutdown(m, time.Minute); err != nil {
    			t.Errorf("first Shutdown = %v, want nil", err)
    		}
    		if _, err := shutdown(m, time.Minute); err != nil {
    			t.Errorf("second Shutdown = %v, want nil", err)
    		}
    	})
    }
hints:
  - "The workers can stop by themselves: `for msg := range queue` ends when the queue is closed and empty. Who may close it, and how do you make sure no `Enqueue` sends after that?"
  - "A mutex held by both `Enqueue` and the code that closes the queue, with a `closed` flag, makes \"check, then send\" and \"close\" impossible to interleave."
  - "Keep two contexts apart: the one that interrupts sends is cancelled only when Shutdown runs out of time. A `done` channel closed after the workers' `WaitGroup` lets Shutdown `select` on it and on `ctx.Done()`."
```

## The module in one page

This module has been about the questions after `go`. Every goroutine has an owner, a way to stop and someone who waits (lesson 1). Channels carry ownership and signals, and `select` waits on several at once (lesson 2). A context carries the deadline and the cancellation through every call (lesson 3). `errgroup` with `SetLimit` is the shape for N things at once, k at a time, stop on the first failure (lesson 4). A mutex protects state, atomics cover one word, and the race detector proves only what ran (lesson 5). And in production every one of those becomes an operational property: a deadline on every call, a limit on every queue, a shutdown in order, and a dump you can read when something still gets stuck.

The next module, on building services, puts these under a real `net/http` service: handlers, middleware, server timeouts and shutdown in their production setting, a database pool with contexts. The track's capstone then runs all of it on your own machine, where the race detector, real signals and real sockets are available, and where `go test -race` is part of the build.

## Senior signals

- You treat timeouts as a property of the call graph: every outgoing call has one, budgets shrink as they pass down, and you can say what each `http.Server` field bounds and that zero means none.
- You choose block, shed or degrade deliberately for each queue, size limits to the dependency rather than the server, and know that an unbounded queue only moves the failure to memory.
- You use a semaphore with `default` for concurrency limits and `x/time/rate` for rate limits, and share one limiter per budget.
- You write shutdown in order (unready, drain, stop workers, close dependencies) under a deadline shorter than the grace period, and you know what `Shutdown` does not wait for.
- You know the Go 1.23 timer changes, jitter periodic work across a fleet, and use `AfterFunc` knowing its `Stop` does not wait.
- You get a goroutine dump without restarting the service, start from the grouped profile, find the holder rather than the waiters, and read states, minutes and `created by` lines.
- You know what the leak profile can prove and what needs the full dump.

## Check yourself

```quiz
- q: |-
    A request to `/slow` (which takes 2 seconds) is in flight when this server gets SIGTERM. What happens to it?

    ```go
    ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM, os.Interrupt)
    defer stop()
    <-ctx.Done()
    if err := srv.Shutdown(ctx); err != nil {
    	log.Println("shutdown:", err)
    }
    ```
  options: ["It completes: Shutdown waits for active requests to finish", "It is cut off: Shutdown returns `context canceled` at once and main exits", "It completes, because the signal context is only cancelled after a second SIGTERM", "Shutdown panics, because it was given a context that is already done"]
  answer: 1
  explanation: >-
    The context from NotifyContext is already cancelled when Shutdown receives it, and Shutdown returns its context's error as soon as that context is done, after closing the listeners. main then returns and the process exits with the request half done: measured, the log printed shutdown: context canceled and curl reported an empty reply. Give Shutdown a fresh context with its own deadline.
- q: |-
    On Go 1.27, what does this print?

    ```go
    t := time.NewTimer(10 * time.Millisecond)
    time.Sleep(20 * time.Millisecond) // the timer has fired; nobody received
    t.Reset(time.Hour)
    select {
    case <-t.C:
    	fmt.Println("fired")
    case <-time.After(50 * time.Millisecond):
    	fmt.Println("nothing yet")
    }
    ```
  options: ["`fired`, from the tick still buffered in the channel", "`nothing yet`, because Reset discards the earlier expiry", "`fired`, because Reset does nothing on an expired timer", "It panics, because Reset needs Stop and a drain first"]
  answer: 1
  explanation: >-
    Since Go 1.23 timer channels are synchronous, and the time package guarantees that no value from before a Reset can be received after it; Go 1.27 removed the setting that restored the old behaviour. Before 1.23 the channel had a buffer of one and this printed fired, which is why older code stops and drains the timer before every Reset.
- q: >-
    A goroutine dump of a hung service shows 50 goroutines in `[sync.Mutex.Lock, 3 minutes]` at `PriceCache.Get` line 30 (its `Lock`), one goroutine in `[select, 3 minutes]` inside `net/http.(*persistConn).roundTrip` called from `PriceCache.Get` line 35, and the goroutineleak profile reports 0. What is the bug?
  options: ["A deadlock: two locks taken in opposite orders", "A lock held across an HTTP call that has no timeout", "A goroutine leak that the leak profile failed to report", "Lock contention: too many requests for one mutex"]
  answer: 1
  explanation: >-
    The select goroutine is past the Lock, so it holds the mutex, and it has waited three minutes in a round trip that a client without a timeout never abandons; the fifty others queue behind it. There is only one lock, so no ordering deadlock, and contention would show holders that release it. The leak profile cannot prove a goroutine waiting on the network is stuck, so 0 is expected.
- q: >-
    A batch job calls a partner API that allows 100 requests per second, from 50 worker goroutines. Which design keeps it under the limit?
  options: ["Each worker owns a `rate.NewLimiter(100, 1)` and calls `Wait` before each request", "One shared `rate.NewLimiter(100, 1)`; every worker calls `Wait(ctx)` on it", "A semaphore of 100 slots shared by the workers", "Each worker calls `Allow` on a shared limiter and skips the request when it is refused"]
  answer: 1
  explanation: >-
    The limit belongs to the budget, so one limiter shared by every goroutine that spends it; Wait blocks each worker until a token is free and gives up if its context's deadline would pass. Fifty limiters of 100 a second allow 5,000 a second. A semaphore bounds how many calls run at once, not how many start per second, and Allow would drop work a batch job must do.
- q: >-
    A handler's downstream can serve 10 calls at a time. Under an overload of twice its capacity, which change keeps the latency of the requests it does serve low?
  options: ["Run each request in its own goroutine so none waits for another", "Admit a bounded number in flight; answer the rest at once with 503", "Make the queue in front of the downstream large enough for any burst", "Raise the server's WriteTimeout so slow responses can complete"]
  answer: 1
  explanation: >-
    Measured at twice capacity, a goroutine per request served everything with a median wait near a second and nearly a thousand requests in flight, while shedding beyond 20 admitted kept served requests under 50 ms and rejected about half at once. A bigger queue or unlimited goroutines only store the excess, moving the failure to latency and memory, and a longer WriteTimeout lets requests wait longer.
```
