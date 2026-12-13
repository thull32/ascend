---
slug: goroutine-lifetimes
title: "Goroutine lifetimes: an owner, a way to stop, someone who waits"
description: Why nothing can stop a goroutine from outside, the three questions to answer before every go statement, the six leak shapes and what each looks like in a goroutine profile, sync.WaitGroup and wg.Go, who closes a channel, and why Go APIs are synchronous by default.
minutes: 55
difficulty: medium
tags: [go, golang, goroutines, goroutine-leak, waitgroup, channels, synctest, pprof, concurrency]
---
A Python service keeps user sessions in memory and evicts the expired ones once a minute. The background work is a daemon thread, started in the constructor, because that is how Python does background work:

```python
import threading
import time


class SessionStore:
    def __init__(self, ttl: float):
        self._sessions: dict[str, tuple[str, float]] = {}
        self._lock = threading.Lock()
        self._ttl = ttl
        threading.Thread(target=self._janitor, daemon=True).start()

    def _janitor(self) -> None:
        while True:
            time.sleep(60)
            self._evict_expired(time.time())

    def _evict_expired(self, now: float) -> None:
        with self._lock:
            for sid, (_, expires) in list(self._sessions.items()):
                if now > expires:
                    del self._sessions[sid]
```

Ported to Go in the first month, it becomes this, and it compiles, passes its tests and works in production:

```go
type SessionStore struct {
	mu       sync.Mutex
	sessions map[string]session
	ttl      time.Duration
}

func NewSessionStore(ttl time.Duration) *SessionStore {
	s := &SessionStore{sessions: make(map[string]session), ttl: ttl}
	go s.janitor() // a daemon thread, Go edition
	return s
}

func (s *SessionStore) janitor() {
	for now := range time.Tick(time.Minute) {
		s.evictExpired(now)
	}
}
```

In Python this shape was tolerable because a thread is expensive: a process makes one store and keeps it. A goroutine costs about 2 KiB, so Go code creates objects like this freely: one store per tenant, a new one on every configuration reload, one per test. Each `NewSessionStore` starts a goroutine that never ends, and that goroutine holds `s`, so the store and every session in it stay reachable forever. Measured on this lesson's machine (Go 1.27.1, a 32-thread Ryzen 9 9950X3D under WSL2): creating and dropping 100 stores of 10,000 sessions each left 100 goroutines running and **103.9 MiB** still reachable after a forced garbage collection. The fixed version below left 0 goroutines and 0.0 MiB. The review comment the original draws is one line: "How does this goroutine stop?"

This lesson is about answering that question before you type `go`, for every goroutine: who owns it, how it stops, and who waits for it. It assumes the scheduler, channels and the fan-out leak from [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) and goes past them: why the rule exists, the six shapes a leak takes and how each looks in a profile, `sync.WaitGroup` and `wg.Go`, who closes a channel, and why Go APIs are synchronous unless they have a reason not to be.

## Nothing can stop a goroutine from outside

The rule follows from one property of the language. The specification's section on go statements says it directly: "When the function terminates, its goroutine also terminates." There is no other way out. A goroutine has no handle you can hold, no ID the language exposes, no `kill`, no `interrupt`. `asyncio` lets you call `task.cancel()`, which raises `CancelledError` inside the task at its next `await`, and Rust cancels an async task by dropping its future (the Rust track's lesson on tasks and cancellation); Go has no equivalent. Cancellation in Go is cooperative only: a goroutine stops because its own code noticed a signal and returned.

Two more facts close the remaining exits:

1. **The garbage collector never collects a goroutine.** Every goroutine's stack is a root, so everything its stack refers to is live. Go Code Review Comments, "Goroutine Lifetimes", says it in one sentence: the garbage collector will not terminate a goroutine even if the channels it is blocked on are unreachable.
2. **Process exit is the only external stop.** The specification's section on program execution says that when `main` returns the program exits, and it "does not wait for other (non-main) goroutines to complete". Their deferred calls do not run. Every goroutine is already what Python calls a daemon thread, which is why Go has no `daemon` flag and why "it dies with the process" is not a plan for anything that runs inside a long-lived server.

A third fact explains why "who waits" is a separate question. The memory model's section on goroutine destruction says the exit of a goroutine is not synchronized before any event in the program. You cannot observe that a goroutine has finished, or see what it wrote, unless it tells you through a channel operation, a lock or a `WaitGroup`. If anyone needs to know that a goroutine is done, its exit has to be an event you designed.

## Three questions before every `go`

Go's style documents agree on the rule and differ only in wording. Go Code Review Comments, "Goroutine Lifetimes": "When you spawn goroutines, make it clear when - or whether - they exit." Google's Go style decisions, "Goroutine lifetimes": "Concurrent code should be written such that the goroutine lifetimes are obvious." Dave Cheney's 2016 post ["Never start a goroutine without knowing how it will stop"](https://dave.cheney.net/2016/12/22/never-start-a-goroutine-without-knowing-how-it-will-stop) gave the rule its most quoted form, and his [*Practical Go* workshop notes](https://dave.cheney.net/practical-go/presentations/qcon-china.html) have a section with nearly the same title. Uber's style guide (one company's conventions, though widely copied) adds the third question: every goroutine must have a predictable stop time or a stop signal, and "there must be a way for code to block and wait for the goroutine to finish."

So, before every `go` statement, answer three questions:

- **Owner.** Which function or value is responsible for this goroutine? The owner is the code that started it, or a type that holds it.
- **Stop.** What makes the goroutine's function return? Name the line: a closed input channel, a cancelled context, a buffered send that cannot block, a loop that ends.
- **Waiter.** Who learns that it has returned, and how? A `WaitGroup`, a `done` channel, or "nobody, and here is why that is safe".

| Goroutine | Owner | How it stops | Who waits |
|---|---|---|---|
| Fan-out worker inside a request | The function that fans out | Its work finishes or the request's context is cancelled | The fan-out function, before it returns (or a buffered channel makes waiting unnecessary) |
| Background loop of a long-lived value (cache refresher, janitor) | The value | Its `Close` or `Stop`, or the context passed to its `Run` | `Close`, which returns only after the loop has exited |
| Server accept loop, signal handler | `main` | Process shutdown, ideally through a context | `main`, during graceful shutdown |
| `go sendEmail(u)` inside an HTTP handler | Nobody | Unknown | Nobody: the shape to reject in review |

The last row is the one that leaks. Each of the others has a line of code you can point at for each answer.

## The idiom: a stop signal and a way to wait

Here is the session store as a Go engineer writes it. The eviction loop becomes a method that blocks until its context is cancelled; the caller decides where it runs. A context's `Done()` returns a channel that is closed when the context is cancelled (the context lesson covers the rest of the API).

```go
// Run evicts expired sessions every interval until ctx is cancelled.
// It blocks; the caller decides where it runs and when it stops.
func (s *SessionStore) Run(ctx context.Context, every time.Duration) {
	t := time.NewTicker(every)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case now := <-t.C:
			s.evictExpired(now)
		}
	}
}
```

`select` waits for whichever case is ready first; the next lesson covers it in depth. The service's `main` runs `go store.Run(ctx, time.Minute)` next to the HTTP server and cancels `ctx` at shutdown, and a test runs it and cancels it in cleanup. Every answer to the three questions is now visible at the call site.

Sometimes the type has to own its goroutine: a library value whose users should not have to know there is a loop inside. Then the type owes its caller a `Close` that stops the loop and waits for it:

```go
// ManagedStore owns its janitor goroutine, so it owes its caller a Close.
type ManagedStore struct {
	*SessionStore
	cancel context.CancelFunc // asks the janitor to return; safe to call twice
	done   chan struct{}      // closed by the janitor as it returns
}

func NewManagedStore(ttl time.Duration) *ManagedStore {
	ctx, cancel := context.WithCancel(context.Background())
	m := &ManagedStore{
		SessionStore: &SessionStore{sessions: make(map[string]session), ttl: ttl},
		cancel:       cancel,
		done:         make(chan struct{}),
	}
	go func() {
		defer close(m.done)
		m.Run(ctx, time.Minute)
	}()
	return m
}

// Close stops the janitor and returns once it has exited.
// It is safe to call more than once.
func (m *ManagedStore) Close() {
	m.cancel()
	<-m.done
}
```

Trace one lifetime:

| Step | Caller | Janitor goroutine | `ctx.Done()` | `done` |
|---|---|---|---|---|
| 1 | `NewManagedStore` returns | Parked in `select`, waiting on both cases | open | open |
| 2 | (serving requests) | A tick arrives: evicts, parks in `select` again | open | open |
| 3 | `Close` calls `cancel()`, then parks on `<-m.done` | `ctx.Done()` case becomes ready | **closed** | open |
| 4 | still parked | `Run` returns; deferred `t.Stop()`, then deferred `close(m.done)` | closed | **closed** |
| 5 | Receive on `done` completes; `Close` returns | gone | closed | closed |
| 6 | A second `Close`: `cancel()` does nothing; `<-m.done` returns at once | gone | closed | closed |

Three mechanisms carry the design. **Closing a channel is a broadcast**: every receiver, present and future, gets the zero value at once, so a stop signal built on a close cannot be missed, however many goroutines watch it. **`done` turns the goroutine's exit into an event**: the memory model guarantees that a close is synchronized before a receive that returns because the channel is closed, so when `Close` returns, everything the janitor did is visible to the caller. **Idempotence comes from the primitives**: a `CancelFunc` may be called any number of times, and receiving from a closed channel never blocks, so step 6 is safe.

The `defer t.Stop()` deserves a note, because older advice gets it wrong. Before Go 1.23 an unstopped ticker was never garbage collected, and `time.Tick` in a long-lived program was a leak by itself; staticcheck's SA1015 exists for that. Since 1.23 the collector recovers unreferenced tickers, the `time.Tick` documentation now says there is no longer any reason to prefer `NewTicker` when `Tick` will do, and SA1015 stays silent on a module that declares `go 1.27`. The habit code leaked because the goroutine never returned, not because of the ticker. `Stop` is still good hygiene when the loop exits; it no longer fixes anything on its own.

## Prefer synchronous APIs

Go Code Review Comments, "Synchronous Functions": prefer functions that return their results directly, or finish any callbacks or channel operations, before returning. Google's decisions page has a section of the same name and the same advice, and Cheney's [*Practical Go*](https://dave.cheney.net/practical-go/presentations/qcon-china.html) calls it "Leave concurrency to the caller". The argument is about lifetimes: a synchronous function keeps its goroutines inside the call, so the three questions are answered by the function's own `return`. A caller who wants concurrency can add it in one line; a caller who is handed concurrency it did not want cannot remove it.

```go
// FetchReportAsync is the habit: it starts a goroutine the caller cannot see.
// The caller must receive exactly once, or the goroutine blocks forever.
func FetchReportAsync(ctx context.Context, id string) <-chan Result {
	ch := make(chan Result)
	go func() {
		r, err := FetchReport(ctx, id)
		ch <- Result{r, err}
	}()
	return ch
}

// FetchReport is the idiom: it returns when the work is done.
func FetchReport(ctx context.Context, id string) (Report, error) {
	return Report{ID: id}, ctx.Err() // stands in for a network call
}

// FetchAll adds the concurrency at the call site, where its lifetime is
// visible: every goroutine has finished when FetchAll returns.
func FetchAll(ctx context.Context, ids []string) ([]Report, []error) {
	reports := make([]Report, len(ids))
	errs := make([]error, len(ids))
	var wg sync.WaitGroup
	for i, id := range ids {
		wg.Go(func() {
			reports[i], errs[i] = FetchReport(ctx, id)
		})
	}
	wg.Wait()
	return reports, errs
}
```

Every caller of `FetchReportAsync` that forgets to receive (an early `return` on another error is enough) leaks a goroutine. `FetchAll` cannot leak: its goroutines write to distinct slice elements and are all finished when `Wait` returns. The same reasoning retires a Python habit: a goroutine feeding a channel to imitate a generator. Since Go 1.23, a function returning `iter.Seq[T]` is ranged over synchronously, with no goroutine and nothing to leak when the loop breaks early; the generics lesson covers it.

A function may start a goroutine that outlives it when the goroutine is the point of the type: a connection pool's opener, a cache refresher, a server. Then the type is the owner and it owes its caller:

- **A stop method that waits.** `Close`, `Stop` or `Shutdown`, which returns only after the goroutine has exited, and is safe to call twice. `http.Server` is the standard library's model: `ListenAndServe` blocks (synchronous, so you choose where it runs) and `Shutdown` stops it and waits for active connections. `sql.DB` starts a connection-opener goroutine in `OpenDB`, and `Close` stops it.
- **Documentation when it does not wait.** `context.AfterFunc` returns a `stop` function and documents that it "does not wait for f to complete before returning". `time.AfterFunc` returns a `*Timer` whose `Stop` cancels a call that has not started. If your stop does not wait, say so in the doc comment, as these do.
- **A place for errors.** A goroutine that can fail needs somewhere to report it: a channel, a callback, an error returned from `Close`. Logging and carrying on is a decision, not a default.

## `sync.WaitGroup`: `Add` before `go`, or let `Go` do it

A `WaitGroup` is a counter. `Add(n)` raises it, `Done` lowers it by one, and `Wait` blocks until it is zero. That is the whole mechanism, and it explains the rule in the `Add` documentation: calls with a positive delta that occur when the counter is zero must happen before a `Wait`. If `Wait` finds zero, it returns, whether or not goroutines that intend to call `Add` exist. Here is the mistake:

```go
func resizeAll(images []string) int64 {
	var done atomic.Int64
	var wg sync.WaitGroup
	for range images {
		go func() {
			wg.Add(1) // too late: Wait may already have seen zero
			defer wg.Done()
			done.Add(1)
		}()
	}
	wg.Wait()
	return done.Load()
}
```

A `main` that calls it five times with 100 images and prints how many had finished each time `resizeAll` returned:

```text
$ GOMAXPROCS=1 ./resize
0 0 0 0 0 
$ GOMAXPROCS=32 ./resize
69 82 0 1 1 
$ GOMAXPROCS=32 ./resize
53 17 15 15 21 
$ GOMAXPROCS=32 ./resize
58 0 1 13 1 
```

Trace the single-processor run. The loop executes 100 `go` statements; each creates a runnable goroutine, but none runs, because the only processor is busy running the loop. `wg.Wait()` reads the counter: 0. It returns. `resizeAll` returns 0, and only then do the 100 goroutines run, each raising the counter to 1 and back to 0 with nobody waiting. On 32 processors some goroutines reach `Add` before `Wait` reads the counter, so the answer is a different wrong number every time: anything from 0 to 94 across the runs measured for this lesson, depending on what else the machine was doing. The exercises in this track run on one processor, which turns this race into a deterministic failure; your laptop turns it into a flaky one.

Both linters catch it:

```text
$ go vet .
wg_add_race.go:14:10: WaitGroup.Add called from inside new goroutine
$ staticcheck .
wg_add_race.go:14:4: should call wg.Add(1) before starting the goroutine to avoid a race (SA2000)
```

Go 1.25 added `wg.Go(f)`, which calls `Add(1)`, starts `f` in a new goroutine and calls `Done` when `f` returns, so the mistake cannot be written. The `sync` documentation for `Add` and `Done` now says "Callers should prefer WaitGroup.Go", and `go fix` on Go 1.27 rewrites the old pattern for you:

```text
$ go fix -diff .
--- /…/wg_add_done.go (old)
+++ /…/wg_add_done.go (new)
@@ -5,11 +5,9 @@
 func All(fs []func()) {
 	var wg sync.WaitGroup
 	for _, f := range fs {
-		wg.Add(1)
-		go func() {
-			defer wg.Done()
+		wg.Go(func() {
 			f()
-		}()
+		})
 	}
 	wg.Wait()
 }
```

The documentation adds that `f` must not panic; an unrecovered panic in any goroutine ends the process anyway. A `WaitGroup` must not be copied after first use; pass it by pointer, and see the lesson on sharing memory safely for why `go vet` checks that.

A `WaitGroup` answers exactly one question, "have they all finished?", and it is the wrong tool for the neighbouring ones:

| You need | `WaitGroup` gives you | Use instead |
|---|---|---|
| The first error, and the others cancelled | Nothing: it carries no errors | `errgroup.WithContext` (the errgroup lesson) |
| The results | Nothing | Distinct slice indices, as in `FetchAll`, or a channel |
| At most `n` running at once | Nothing: it counts, it does not limit | `errgroup`'s `SetLimit` or a semaphore |
| To stop waiting after a timeout | Nothing: `Wait` has no timeout | Make the workers stoppable, then wait |

The last row hides a trap. The usual workaround is a helper that waits in a goroutine and races it against a timer:

```go
// waitTimeout is the shape to avoid: when it gives up, the goroutine it
// started is still blocked in Wait, and so is everything Wait is waiting for.
func waitTimeout(wg *sync.WaitGroup, d time.Duration) bool {
	done := make(chan struct{})
	go func() {
		wg.Wait()
		close(done)
	}()
	select {
	case <-done:
		return true
	case <-time.After(d):
		return false
	}
}
```

When it returns `false`, it has added one leaked goroutine to the ones it was waiting for. A timeout on waiting does not stop the work; cancelling the work does, and then a plain `Wait` returns promptly.

## Who closes a channel

`close(ch)` means one thing: no more values will be sent. The specification's section on close says exactly that, and adds that sending to or closing a closed channel, or closing a nil channel, causes a run-time panic. Every ownership rule follows from that meaning:

1. **The sender closes, never the receiver.** Only the sender knows that no more sends will happen. A receiver that closes a channel to tell the producer to stop turns the producer's next send into a crash. A consumer that wants the first three values and then "stops" the producer:

    ```go
    for v := range ch {
    	if v == 3 {
    		close(ch) // the receiver "stops" the producer
    		break
    	}
    	fmt.Println(v)
    }
    ```

    ```text
    0
    1
    2
    panic: send on closed channel

    goroutine 19 [running]:
    main.numbers(...)
    	/…/receiver_closes.go:8
    ```

    The producer was parked in a send; closing the channel woke it with a panic. The type system can enforce this rule for you: return `<-chan T` from the function that owns the sending (here `func numbers() <-chan int`), and a receiver's `close` no longer compiles:

    ```go fails
    func main() {
    	ch := numbers()
    	<-ch
    	close(ch)
    }
    ```

    ```text
    ./receive_only_close.fails.go:17:8: invalid operation: cannot close receive-only channel ch (variable of type <-chan int)
    ```

2. **One owner closes.** With several senders, none of them can know it is the last, so none closes. A coordinator that waits for all of them (a `WaitGroup`) closes once, as in the worker pool in [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials).

3. **A receiver that wants to stop early owns a different channel.** It creates a `done` channel, passes it to the producer, and closes it. Ownership is symmetrical: the producer closes the data channel it sends on, the consumer closes the signal channel it created.

    ```go
    // numbers sends 0, 1, 2, ... on the channel it returns, until done is closed.
    // It is the only sender on out, so it is the one that closes it.
    func numbers(done <-chan struct{}) <-chan int {
    	out := make(chan int)
    	go func() {
    		defer close(out)
    		for i := 0; ; i++ {
    			select {
    			case out <- i:
    			case <-done:
    				return
    			}
    		}
    	}()
    	return out
    }

    func main() {
    	done := make(chan struct{})
    	defer close(done) // the receiver created done, so the receiver closes it
    	for v := range numbers(done) {
    		if v == 3 {
    			break
    		}
    		fmt.Println(v)
    	}
    }
    ```

4. **Close exactly once.** Two shutdown paths that both call a `Close` built on `close(p.stop)` end the process:

    ```go
    func (p *Poller) Close() { close(p.stop) }

    func main() {
    	p := &Poller{stop: make(chan struct{})}
    	defer p.Close() // the deferred Close in main...
    	p.Close()       // ...and the one in the shutdown path both run
    }
    ```

    ```text
    panic: close of closed channel

    goroutine 1 [running]:
    main.(*Poller).Close(...)
    	/…/double_close.go:7
    ```

    Guard the close with `sync.Once`, or build the stop signal on a `context.CancelFunc`, which is already safe to call twice.

5. **Closing is optional.** An unreachable channel is garbage collected whether or not it was closed. Close a channel only when a receiver needs to learn that the values have ended: a `range`, a `v, ok := <-ch`, or a stop signal.

Asked in review, "who closes this channel?" is a question about design, not syntax. If the answer is "it depends" or "whoever finishes last", the channel has no owner, and the code will eventually either leak a goroutine blocked in `range` or panic on a send during shutdown. A channel field in a struct gets a comment naming its closer, as `done` does in `ManagedStore`.

## Leaks: six shapes and how they look in production

Every leak is a goroutine whose stop condition can no longer happen. They come in six shapes. To find out which ones Go's tools can see, each was produced 100 times in one process, and the increase in `runtime.NumGoroutine()` compared with what Go 1.27's new `goroutineleak` profile reported:

| Shape | Where the goroutine is parked | `NumGoroutine` | `goroutineleak` profile | Fix |
|---|---|---|---|---|
| Send with no receiver: the caller returned early | `chan send` | +100 | +100 | Buffer one slot per sender, or `select` on a stop signal |
| Receive on a channel nobody sends on or closes (a reply that never comes) | `chan receive` | +100 | +100 | The sender closes or replies on every path |
| `range` over a channel whose producer forgot `close` | `chan receive` | +100 | +100 | The producer closes with `defer close(out)` |
| Loop on a ticker with no exit | `chan receive` on the ticker, woken every tick | +100 | **0** | A stop case in the loop: context or `done` |
| Read with no deadline from a peer that never answers | `IO wait` | +100 | **0** | `http.Client{Timeout: …}`, `SetReadDeadline`, or a context-aware call |
| Workers abandoned on the early-return path (four workers, first one errors) | `chan send` | +300 | +300 | Buffer, or cancel and drain before returning |

Three of the six are invisible to the leak profile, and that is by design. The `goroutineleak` profile, an experiment in Go 1.26 and generally available in 1.27 at `runtime/pprof` and the `/debug/pprof/goroutineleak` endpoint, runs a special garbage collection: a goroutine blocked on a channel, mutex or condition variable that no runnable goroutine can reach is provably stuck, and it is reported. A ticker loop is not stuck; it wakes up every minute forever. A goroutine in a network read is waiting on the operating system, not on a Go primitive. And the release notes warn that a primitive reachable from a global or from a running goroutine's locals cannot be proved stuck either. The opening's janitor is a ticker loop, which is why its 100 goroutines never appear in this profile. For those, `NumGoroutine` exported as a metric is still the detector: a leak is a line that only goes up.

What does a leaked goroutine cost? Measured with 10,000 leaked senders, after two forced collections: each held **about 2 KiB of stack and 0.7 KiB of heap** (its goroutine record, the channel and the closure). When the leaked goroutine held a 64 KiB response body it was trying to send, each held **64.7 KiB of heap**: a leak retains everything the parked goroutine's stack can reach, and the stack is usually the small part. [Actors, channels and CSP](/learn/systems/concurrency/actors-channels-and-csp) measured the same effect from a timeout path: 128 MiB for 2,000 abandoned 64 KiB fetches.

In production the goroutine profile is how you find the line. `/debug/pprof/goroutine?debug=1` groups goroutines by identical stack, so a leak is one enormous group:

```text
goroutine profile: total 20001
20000 @ 0x47d82a 0x41421c 0x413e17 0x4dedef 0x483561
#	0x4dedee	main.fetchFirst.func1+0x8e	/…/leak_retention.go:24
```

and the leak profile, with `debug=2`, marks each goroutine it has proved stuck:

```text
goroutine 5 [chan send (leaked)]:
main.fetchFirst.func1()
	/…/leak_retention.go:24 +0x8f
created by main.fetchFirst in goroutine 1
	/…/leak_retention.go:22 +0x37
```

The `created by` line names the owner that did not answer the three questions. Reading full goroutine dumps from a hung service is the subject of the module's last lesson.

## How it fails in production

**Memory creeps up for days and the goroutine count tracks traffic.** Symptom: `NumGoroutine` and resident memory rise together, faster on busy days, with nothing in the logs; restarts "fix" it. Diagnosis: the goroutine profile shows one group of tens of thousands parked at `chan send` in a fan-out, and the leak profile lists the same stack. Fix: give each sender a guaranteed exit (a buffer sized to the number of senders, or a `select` on a stop signal), cancel the work that is no longer needed, and add a regression test that fails on the leak (the first exercise is that test).

**Goroutine count grows with configuration reloads, not with traffic.** Symptom: a step up in `NumGoroutine` and heap at every reload or tenant onboarding, flat in between. Diagnosis: the leak profile reports nothing; the goroutine profile shows one goroutine per reload parked in a `select` or a ticker loop inside a constructor, the opening's shape. Each one pins the old object and its data. Fix: an owner and a stop: `Run(ctx)` or a `Close` that waits, and the reload path closes the old value before dropping it.

**A downstream hangs and goroutines pile up behind it.** Symptom: one dependency stops answering without closing connections; goroutines pile up in `IO wait` under `net.(*conn).Read`. Diagnosis: the goroutine profile groups thousands on one read; `http.DefaultClient` was used, and a `Client` timeout of zero means no timeout. Fix: a deadline on every network call (a client `Timeout`, a context with a deadline, `SetReadDeadline` on raw connections), which the context lesson makes systematic.

**Shutdown crashes with `send on closed channel` or `close of closed channel`.** Symptom: the process panics only while stopping, so the error is noticed weeks later in a deploy log. Diagnosis: the stack names a sender still running after a receiver or a second party closed its channel, or two shutdown paths that both close. Fix: one owner per channel, `<-chan` in signatures so receivers cannot close, and `sync.Once` or a `CancelFunc` for stop signals.

## Testing for leaks, and where the community splits

Three tools find leaks, and Go teams disagree about which to rely on.

| | `go.uber.org/goleak` | `testing/synctest` (Go 1.25+) | `goroutineleak` profile (Go 1.27+) |
|---|---|---|---|
| Where it runs | Tests: `defer goleak.VerifyNone(t)` or `VerifyTestMain` | Tests: the code under test runs in a bubble | Production, on demand |
| What it detects | Any goroutine left at the end that was not there at the start | Bubble goroutines still blocked when the test ends, reported as a deadlock with their stacks | Goroutines provably blocked forever |
| Ticker loops and I/O | Yes (it compares goroutine lists) | Ticker loops yes (time is simulated); real I/O is outside what a bubble can manage | No |
| Determinism | Retries (20 attempts by default, with growing sleeps) while goroutines wind down, so a slow exit can still fail it | Deterministic: time advances only when every goroutine is blocked | Exact for what it proves |
| Limits | `VerifyNone` is incompatible with `t.Parallel`; a third-party dependency | Mutexes and system calls do not count as durably blocking | Misses goroutines reachable from globals or running code |

Uber's guide tells you to use `goleak` in packages that start goroutines, and many teams run `VerifyTestMain` in every package as a safety net. The newer school, following the Go team's own `synctest`, prefers tests in which the leak is a deterministic failure rather than a polled one, and time is simulated so a one-hour refresh interval costs nothing. This course's position: test code that owns goroutines with `synctest`, as both exercises below do; keep `goleak.VerifyTestMain` as a package-wide net where tests touch real I/O that a bubble cannot manage; and in production, export `NumGoroutine`, scrape the leak profile, and alert on growth.

Two more disagreements come up in review:

- **Should a constructor start a goroutine?** One camp says never: expose `Run(ctx) error` and let the caller run it, which keeps the API synchronous and the lifetime in the caller's hands (Google's decisions page shows this shape in its goroutine-lifetimes example). The other camp points at `sql.DB`: a user of a pool should not have to run its housekeeping. This course prefers `Run(ctx)`, and accepts a constructor that starts a goroutine when the type's users would otherwise all write the same boilerplate, provided it has a `Close` that waits.
- **How big may a buffer be?** Uber's guide says channel size is one or none, and any other size deserves "a high level of scrutiny". The fan-out fix buffers to the number of senders. Both are defensible: the scrutiny Uber asks for is satisfied when the size is the exact number of sends, because then the buffer is a proof that no send blocks, not a guess about load. A buffer sized for "probably enough" is what the rule is aimed at.

## When to break the rule

- **Process-lifetime goroutines in `main`.** A signal handler, a metrics flusher, an accept loop: they run until the process exits, and [Cheney's post](https://dave.cheney.net/2016/12/22/never-start-a-goroutine-without-knowing-how-it-will-stop) names this as the exception that is rare enough not to count. Even these benefit from a context, so that graceful shutdown (the module's last lesson) can stop them in order.
- **A goroutine whose exit is guaranteed with nobody waiting.** The fan-out straggler that sends into a buffered channel and exits is fine unwaited: its exit needs no receiver, and its work stops when the context is cancelled. Go Code Review Comments names the remaining risk: a goroutine still running after its result is no longer needed may race with a caller that modifies inputs it is still reading. When the goroutine reads mutable shared data, wait for it.
- **Tests and short-lived commands.** A program that exits in seconds may use `time.Tick` and unowned goroutines; staticcheck's own SA1015 explanation names tests, commands and endless functions as the places `time.Tick` was always acceptable.

## What a reviewer flags

- **A `go` statement with no visible stop.** Ask for the line that makes the function return. Fix: a stop case, a closed input, or a bounded send.
- **A constructor that starts a goroutine and a type with no `Close`.** Fix: `Run(ctx)`, or a `Close` that signals, waits and is idempotent.
- **An unbuffered result channel with an early `return` in the receiving loop.** Fix: one slot per sender, or a `select` on a stop signal in the sender, plus cancelling the abandoned work.
- **`wg.Add(1)` inside the goroutine.** `go vet` and SA2000 report it. Fix: `wg.Go`, or `Add` before `go`.
- **A receiver calling `close`.** Fix: return `<-chan T` so it cannot compile, and give the receiver its own `done` channel.
- **`close` on a path that can run twice.** Fix: `sync.Once`, or a `CancelFunc`.
- **A network call with no deadline in a goroutine.** Fix: a client timeout or a context deadline.
- **A timeout on `Wait` instead of cancellation of the work.** Fix: make the workers stoppable and wait for them.
- **A function that returns a channel where it could return a value.** Fix: make it synchronous and let the caller add concurrency.

## Exercises

Both exercises run their tests in `testing/synctest` bubbles: time is simulated, so an hour passes instantly, and the test can count every goroutine your code starts. A leak fails the test with a count, and then the bubble reports the stuck goroutines with the line each is parked on.

```exercise
id: first-healthy-replica
title: "Fix it: a fan-out that leaves its probes behind"
prompt: |
  `FirstHealthy` asks every replica of a service whether it is healthy, all
  at once, and returns the first one that says yes. Its answers are right,
  and every call that finds a healthy replica early leaves goroutines
  behind: the slower probes have nobody to hand their answer to, and a
  probe to a replica that never answers waits forever.

  Fix it so that, when `FirstHealthy` returns, every goroutine it started
  has finished or is certain to finish soon: no probe can block delivering
  an answer nobody will read, and probes still running are told to give
  up. It must still answer as soon as the first healthy replica does,
  without waiting for the others to finish on their own.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import "context"

    type result struct {
    	replica string
    	healthy bool
    }

    // FirstHealthy probes every replica concurrently and returns the first one
    // whose probe reports healthy, or "", false if none is.
    func FirstHealthy(ctx context.Context, replicas []string, probe func(context.Context, string) bool) (string, bool) {
    	results := make(chan result)
    	for _, r := range replicas {
    		go func() {
    			results <- result{r, probe(ctx, r)}
    		}()
    	}
    	for range replicas {
    		res := <-results
    		if res.healthy {
    			return res.replica, true
    		}
    	}
    	return "", false
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"runtime"
    	"sync/atomic"
    	"testing"
    	"testing/synctest"
    	"time"
    )

    // Each test runs in a synctest bubble: time is simulated, so an hour-long
    // probe costs nothing, and the bubble knows every goroutine the code starts.

    // replica describes how a fake replica answers a probe.
    type replica struct {
    	after   time.Duration // how long the probe takes
    	healthy bool
    	hangs   bool // never answers; gives up only when its context is cancelled
    }

    // prober returns a probe function for the given replicas. Like a real
    // network probe, it gives up when its context is cancelled; cancelled counts
    // the probes that did.
    func prober(replicas map[string]replica, cancelled *atomic.Int32) func(context.Context, string) bool {
    	return func(ctx context.Context, name string) bool {
    		r := replicas[name]
    		var answer <-chan time.Time // nil: a hung replica never answers
    		if !r.hangs {
    			answer = time.After(r.after)
    		}
    		select {
    		case <-answer:
    			return r.healthy
    		case <-ctx.Done():
    			cancelled.Add(1)
    			return false
    		}
    	}
    }

    // leftovers lets every goroutine that can still finish do so (a simulated
    // day passes), then reports how many goroutines are still blocked.
    func leftovers(before int) int {
    	time.Sleep(24 * time.Hour)
    	synctest.Wait()
    	return runtime.NumGoroutine() - before
    }

    func TestReturnsTheFastestHealthyReplica(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		replicas := map[string]replica{
    			"eu-1": {after: 30 * time.Millisecond, healthy: true},
    			"eu-2": {after: 10 * time.Millisecond, healthy: true},
    			"eu-3": {after: 5 * time.Millisecond, healthy: false},
    		}
    		got, ok := FirstHealthy(context.Background(), []string{"eu-1", "eu-2", "eu-3"}, prober(replicas, new(atomic.Int32)))
    		if got != "eu-2" || !ok {
    			t.Errorf("FirstHealthy = %q, %v; want %q, true", got, ok, "eu-2")
    		}
    		if n := leftovers(before); n != 0 {
    			t.Errorf("goroutines still blocked a day after FirstHealthy returned: %d, want 0", n)
    		}
    	})
    }

    func TestReportsNoneWhenNoReplicaIsHealthy(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		replicas := map[string]replica{
    			"eu-1": {after: 10 * time.Millisecond},
    			"eu-2": {after: 20 * time.Millisecond},
    		}
    		got, ok := FirstHealthy(context.Background(), []string{"eu-1", "eu-2"}, prober(replicas, new(atomic.Int32)))
    		if got != "" || ok {
    			t.Errorf("FirstHealthy = %q, %v; want \"\", false", got, ok)
    		}
    		if n := leftovers(before); n != 0 {
    			t.Errorf("goroutines still blocked a day after FirstHealthy returned: %d, want 0", n)
    		}
    	})
    }

    func TestLeavesNoGoroutineBlockedAfterAnEarlyAnswer(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		replicas := map[string]replica{
    			"eu-1": {after: 10 * time.Millisecond, healthy: true},
    			"eu-2": {after: 20 * time.Millisecond, healthy: true},
    			"eu-3": {after: 30 * time.Millisecond, healthy: true},
    		}
    		FirstHealthy(context.Background(), []string{"eu-1", "eu-2", "eu-3"}, prober(replicas, new(atomic.Int32)))
    		if n := leftovers(before); n != 0 {
    			t.Errorf("goroutines still blocked a day after FirstHealthy returned: %d, want 0 (who receives the slower probes' answers?)", n)
    		}
    	})
    }

    func TestCancelsProbesStillRunningWhenItReturns(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		ctx, cancel := context.WithCancel(context.Background())
    		defer cancel()
    		var cancelled atomic.Int32
    		replicas := map[string]replica{
    			"eu-1": {after: 10 * time.Millisecond, healthy: true},
    			"eu-2": {hangs: true},
    		}
    		FirstHealthy(ctx, []string{"eu-1", "eu-2"}, prober(replicas, &cancelled))
    		if n := leftovers(before); n != 0 {
    			t.Errorf("goroutines still blocked a day after FirstHealthy returned: %d, want 0 (eu-2 never answers: what tells its probe to give up?)", n)
    		}
    		if n := cancelled.Load(); n != 1 {
    			t.Errorf("hung probes that saw their context cancelled: %d, want 1", n)
    		}
    	})
    }

    func TestAnswersWithoutWaitingForSlowProbes(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		replicas := map[string]replica{
    			"eu-1": {after: time.Hour, healthy: true},
    			"eu-2": {after: 10 * time.Millisecond, healthy: true},
    		}
    		start := time.Now()
    		FirstHealthy(context.Background(), []string{"eu-1", "eu-2"}, prober(replicas, new(atomic.Int32)))
    		if took := time.Since(start); took != 10*time.Millisecond {
    			t.Errorf("FirstHealthy took %v; want 10ms, the time of the first healthy answer", took)
    		}
    		if n := leftovers(before); n != 0 {
    			t.Errorf("goroutines still blocked a day after FirstHealthy returned: %d, want 0", n)
    		}
    	})
    }

    func TestHandlesNoReplicas(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		got, ok := FirstHealthy(context.Background(), nil, prober(nil, new(atomic.Int32)))
    		if got != "" || ok {
    			t.Errorf("FirstHealthy(nil) = %q, %v; want \"\", false", got, ok)
    		}
    	})
    }
hints:
  - "Count sends and receives. After the early return, who receives the slower probes' answers? A channel with room for every answer needs no receiver."
  - "The probe takes a context. `context.WithCancel(ctx)` gives you one you can cancel, and `defer cancel()` cancels it on every return path."
  - "Each change on its own passes some tests and not others. One answers how a sender exits; the other answers how the work stops."
```

```exercise
id: rates-refresher
title: "Make it idiomatic: stop the refresher with a channel, not a flag"
prompt: |
  `Rates` keeps exchange rates fresh with a background goroutine, and it
  already has an owner's API: `NewRates` starts the refresher and `Close`
  stops it and waits. Every test passes. The shape is the one a Python
  engineer brings from `threading.Event`: a flag the loop checks, a
  `time.Sleep` so that it checks often, and a `Close` that sets the flag
  and polls until the loop reports it has stopped. Each refresher wakes
  100 times a second to find nothing to do: measured, 1,000 of them used
  8 to 10% of a core doing nothing, against 0% for 1,000 goroutines
  waiting on a channel. And `Close` is only as prompt as the polling.

  Rewrite the stop signal and the wait the way a Go reviewer expects: the
  loop waits on a ticker and on a stop signal at the same time, `Close`
  fires the stop signal by closing a channel (or cancelling a context),
  and the loop announces its own exit on a channel that `Close` waits on.
  No flags and no sleeping. `Close` must stay safe to call twice.

  Done when the tests still pass and the checks are quiet: this exercise
  forbids `time.Sleep` and `sync/atomic` in your file.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"sync"
    	"sync/atomic"
    	"time"
    )

    // Rates holds currency exchange rates and refreshes them in the background.
    type Rates struct {
    	fetch   func() (map[string]float64, error)
    	every   time.Duration
    	mu      sync.Mutex
    	rates   map[string]float64
    	stop    atomic.Bool
    	stopped atomic.Bool
    }

    // NewRates fetches the rates once, then refreshes them every interval until
    // Close is called. A failed refresh keeps the previous rates.
    func NewRates(fetch func() (map[string]float64, error), every time.Duration) (*Rates, error) {
    	m, err := fetch()
    	if err != nil {
    		return nil, err
    	}
    	r := &Rates{fetch: fetch, every: every, rates: m}
    	go r.refresh()
    	return r, nil
    }

    func (r *Rates) refresh() {
    	defer r.stopped.Store(true)
    	next := time.Now().Add(r.every)
    	for !r.stop.Load() {
    		if time.Now().Before(next) {
    			time.Sleep(10 * time.Millisecond) // look at the flag 100 times a second
    			continue
    		}
    		if m, err := r.fetch(); err == nil {
    			r.mu.Lock()
    			r.rates = m
    			r.mu.Unlock()
    		}
    		next = next.Add(r.every)
    	}
    }

    // Get returns the latest rate for a currency code.
    func (r *Rates) Get(code string) (float64, bool) {
    	r.mu.Lock()
    	defer r.mu.Unlock()
    	rate, ok := r.rates[code]
    	return rate, ok
    }

    // Close stops the background refresh and returns once it has stopped.
    // It is safe to call more than once.
    func (r *Rates) Close() {
    	r.stop.Store(true)
    	for !r.stopped.Load() {
    		time.Sleep(time.Millisecond)
    	}
    }
test_file:
  go: |
    package exercise

    import (
    	"errors"
    	"runtime"
    	"sync/atomic"
    	"testing"
    	"testing/synctest"
    	"time"
    )

    // Each test runs in a synctest bubble: time is simulated, so an hour passes
    // instantly, and the bubble knows every goroutine the code starts.

    // source is a fake rates service. Call n returns {"EUR": n}, takes as long
    // as slow[n] (default: no time), and fails if fail[n] is set.
    type source struct {
    	calls    atomic.Int32
    	inFlight atomic.Bool
    	slow     map[int32]time.Duration
    	fail     map[int32]bool
    }

    func (s *source) fetch() (map[string]float64, error) {
    	n := s.calls.Add(1)
    	s.inFlight.Store(true)
    	defer s.inFlight.Store(false)
    	time.Sleep(s.slow[n])
    	if s.fail[n] {
    		return nil, errors.New("rates service unavailable")
    	}
    	return map[string]float64{"EUR": float64(n)}, nil
    }

    // leftovers lets every goroutine that can still finish do so (a simulated
    // hour passes), then reports how many goroutines are still running or blocked.
    func leftovers(before int) int {
    	time.Sleep(time.Hour)
    	synctest.Wait()
    	return runtime.NumGoroutine() - before
    }

    func TestGetServesTheFirstFetchAtOnce(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		r, err := NewRates((&source{}).fetch, time.Second)
    		if err != nil {
    			t.Fatalf("NewRates: %v", err)
    		}
    		defer r.Close()
    		if got, ok := r.Get("EUR"); got != 1 || !ok {
    			t.Errorf("Get(%q) = %v, %v; want 1, true", "EUR", got, ok)
    		}
    	})
    }

    func TestNewRatesReportsAFailedFirstFetch(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		src := &source{fail: map[int32]bool{1: true}}
    		if r, err := NewRates(src.fetch, time.Second); err == nil {
    			r.Close()
    			t.Fatal("NewRates succeeded; want the fetch error")
    		}
    		if n := leftovers(before); n != 0 {
    			t.Errorf("goroutines left after a failed NewRates: %d, want 0", n)
    		}
    	})
    }

    func TestRefreshesEveryInterval(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		src := &source{}
    		r, err := NewRates(src.fetch, time.Second)
    		if err != nil {
    			t.Fatalf("NewRates: %v", err)
    		}
    		defer r.Close()
    		time.Sleep(3500 * time.Millisecond)
    		if n := src.calls.Load(); n != 4 {
    			t.Errorf("fetches after 3.5s with a 1s interval: %d, want 4", n)
    		}
    		if got, _ := r.Get("EUR"); got != 4 {
    			t.Errorf("Get(%q) = %v, want 4 (the latest fetch)", "EUR", got)
    		}
    	})
    }

    func TestKeepsTheLastGoodRatesWhenARefreshFails(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		src := &source{fail: map[int32]bool{3: true}}
    		r, err := NewRates(src.fetch, time.Second)
    		if err != nil {
    			t.Fatalf("NewRates: %v", err)
    		}
    		defer r.Close()
    		time.Sleep(2500 * time.Millisecond)
    		if got, _ := r.Get("EUR"); got != 2 {
    			t.Errorf("Get(%q) after a failed refresh = %v, want 2", "EUR", got)
    		}
    	})
    }

    func TestCloseStopsTheRefresher(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		src := &source{}
    		r, err := NewRates(src.fetch, time.Second)
    		if err != nil {
    			t.Fatalf("NewRates: %v", err)
    		}
    		time.Sleep(1500 * time.Millisecond)
    		r.Close()
    		calls := src.calls.Load()
    		if n := leftovers(before); n != 0 {
    			t.Errorf("goroutines left an hour after Close: %d, want 0", n)
    		}
    		if n := src.calls.Load() - calls; n != 0 {
    			t.Errorf("fetches after Close returned: %d, want 0", n)
    		}
    	})
    }

    func TestCloseReturnsPromptly(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		r, err := NewRates((&source{}).fetch, time.Hour)
    		if err != nil {
    			t.Fatalf("NewRates: %v", err)
    		}
    		time.Sleep(time.Second)
    		start := time.Now()
    		r.Close()
    		if took := time.Since(start); took > 50*time.Millisecond {
    			t.Errorf("Close took %v with an hourly refresh, want at most 50ms", took)
    		}
    	})
    }

    func TestCloseWaitsForARefreshInProgress(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		src := &source{slow: map[int32]time.Duration{2: 5 * time.Second}}
    		r, err := NewRates(src.fetch, time.Second)
    		if err != nil {
    			t.Fatalf("NewRates: %v", err)
    		}
    		time.Sleep(2 * time.Second) // the second fetch started at 1s and runs until 6s
    		r.Close()
    		if src.inFlight.Load() {
    			t.Error("Close returned while a fetch was still running; want it to wait")
    		}
    	})
    }

    func TestCloseIsSafeToCallTwice(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		r, err := NewRates((&source{}).fetch, time.Second)
    		if err != nil {
    			t.Fatalf("NewRates: %v", err)
    		}
    		r.Close()
    		r.Close()
    	})
    }
forbid:
  - pattern: '\btime\.Sleep\b'
    message: "Sleeping in a loop to notice a flag is polling: the goroutine wakes up to find nothing to do, and Close is only as quick as the poll. Wait on a channel instead."
  - pattern: '"sync/atomic"'
    message: "A flag the loop has to look at is the shape to replace: Close should close a channel (or cancel a context) that the loop is already waiting on."
hints:
  - "A closed channel is ready to receive from, for every receiver, forever. That makes it a stop signal the loop cannot miss, and a done signal any number of callers can wait on."
  - "The loop becomes a `for` around a `select` with two cases: the stop signal and the ticker's channel. Defer the ticker's `Stop` and the close of your done channel."
  - "Closing a channel twice panics. `sync.Once` guards a close; a `context.CancelFunc` is already safe to call twice."
```

## Senior signals

- Before approving a `go` statement you can name its owner, the line that makes it return, and who waits for it, and you ask for the same in review.
- You explain the rule from the mechanism: nothing stops a goroutine from outside, the collector never reclaims one, and its exit is invisible unless it signals.
- You design background work as `Run(ctx)` first, and when a type must own a goroutine you give it a `Close` that stops, waits and is safe to call twice.
- You can say who closes every channel in a design, keep `close` with the single sender, and use `<-chan` in signatures so a receiver cannot close.
- You use `wg.Go` (Go 1.25+), know why `Add` inside the goroutine loses work, and reach for `errgroup` when you need errors, cancellation or a limit.
- You know which leaks the Go 1.27 `goroutineleak` profile proves and which it cannot see (ticker loops, I/O, globals), and you keep `NumGoroutine` on a dashboard for those.
- You quantify a leak: about 2 KiB of stack per goroutine plus everything its stack references, which is usually the larger part.

## Check yourself

```quiz
- q: |-
    On one processor (`GOMAXPROCS=1`), what does this print?

    ```go
    var wg sync.WaitGroup
    var n atomic.Int64
    for range 100 {
    	go func() {
    		wg.Add(1)
    		defer wg.Done()
    		n.Add(1)
    	}()
    }
    wg.Wait()
    fmt.Println(n.Load())
    ```
  options: ["Some number from 1 to 99, varying by run", "`100`, because Wait blocks until every Done", "`0`, because Wait runs before any Add", "Nothing: Wait deadlocks the program"]
  answer: 2
  explanation: >-
    With one processor, the loop creates 100 runnable goroutines but none runs until main blocks. Wait reads the counter while it is still 0 and returns at once, so main prints 0; the goroutines run afterwards with nobody waiting. On many processors some goroutines get to Add first, which gives a different wrong number on each run (0 to 94 when measured on 32). Add belongs before the go statement, or wg.Go does both.
- q: |-
    What happens when this program runs?

    ```go
    func produce(out chan int) {
    	for i := 0; ; i++ {
    		out <- i
    	}
    }

    func main() {
    	ch := make(chan int)
    	go produce(ch)
    	fmt.Println(<-ch, <-ch)
    	close(ch)
    	time.Sleep(100 * time.Millisecond)
    	fmt.Println("done")
    }
    ```
  options: ["It fails to compile, because main may not close ch", "It prints `0 1`, then `done`, and leaks the producer", "It prints `0 1`, then `done`, and the producer exits", "It prints `0 1`, then panics: send on closed channel"]
  answer: 3
  explanation: >-
    The producer is parked sending 2 when main closes the channel, and closing a channel wakes its parked senders with a panic, which ends the process. Closing does not tell a sender to stop; only the sender may close. It compiles because produce takes a bidirectional chan int; returning a receive-only channel from the producer would have turned main's close into a compile error.
- q: |-
    A reviewer reads this constructor. Which change do they ask for?

    ```go
    func NewCache(load func() map[string]string) *Cache {
    	c := &Cache{data: load()}
    	go func() {
    		for range time.Tick(time.Minute) {
    			c.set(load())
    		}
    	}()
    	return c
    }
    ```
  options: ["Add a deferred `recover` so a panic in `load` cannot crash the process", "Give the loop a stop signal and add a `Close` that waits for it", "Replace `time.Tick` with `time.NewTicker`, since an unstopped ticker leaks", "Move the loop into an `init` function so only one copy runs"]
  answer: 1
  explanation: >-
    The goroutine has no way to return, so every Cache ever created keeps its goroutine and its data for the life of the process. The fix is an owner's API: a stop case in the loop and a Close that signals and waits, or a Run(ctx) method the caller runs. Since Go 1.23 unstopped tickers are garbage collected, so time.Tick is no longer the leak, and recover or init do not give the goroutine an exit.
- q: >-
    Go 1.27's goroutineleak profile is enabled in production. Which leaked goroutine will it not report?
  options: ["A loop on `time.Tick` that nothing ever tells to return", "A `range` over a channel that no reachable code will ever close", "A sender on an unbuffered channel whose receiver returned early", "A receive on a reply channel that nobody else references"]
  answer: 0
  explanation: >-
    The profile reports goroutines blocked on a primitive that no runnable goroutine can reach, which proves they can never wake. The ticker loop is not blocked forever: it wakes on every tick, so it is a leak the profile cannot prove. Measured, it reported all 100 leaked senders, receivers and range loops and none of 100 ticker loops; watch NumGoroutine for that kind.
- q: |-
    `validate` is called with four items, one of them invalid. What should the review comment ask for?

    ```go
    func validate(items []string) error {
    	errs := make(chan error)
    	for _, it := range items {
    		go func() { errs <- check(it) }()
    	}
    	for range items {
    		if err := <-errs; err != nil {
    			return err
    		}
    	}
    	return nil
    }
    ```
  options: ["Make `errs` buffered with one slot for each item", "Close `errs` before returning, so the other senders stop", "Call `runtime.GC()` after returning, to free the senders", "Add a `WaitGroup` and call `Wait` before the early return"]
  answer: 0
  explanation: >-
    After the early return nobody receives, so every check still to finish blocks forever on its send; measured, three goroutines stayed parked. A buffer with one slot per sender lets every send complete and every goroutine exit. Closing errs makes those sends panic instead, the collector never reclaims a blocked goroutine, and waiting for senders that are blocked on a send nobody receives never returns.
```
