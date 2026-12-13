---
slug: channels-and-select
title: "Channels and select: a rendezvous, not a queue"
description: Why an unbuffered channel is a synchronisation point and a buffer changes what a send means, close as a broadcast, nil channels in select, timeouts with time.After, a reused Timer or a deadline, pipelines that stop when their consumer does, and iterators instead of generator goroutines, with the costs measured.
minutes: 55
difficulty: medium
tags: [go, golang, channels, select, pipelines, fan-in, fan-out, timers, iterators, concurrency]
---
A Python service reads its configuration through a reader thread and a queue, because that is how Python hands a stream from one thread to another, and `None` marks the end because no line is ever `None`:

```python
import io
import queue
import threading


def lines(f):
    q = queue.Queue(maxsize=100)

    def produce():
        for line in f:
            q.put(line.rstrip("\n"))
        q.put(None)  # sentinel: no more lines

    threading.Thread(target=produce, daemon=True).start()
    return q


q = lines(io.StringIO("host=db1\nport=5432\n\n# replica\nhost=db2\n"))
while (line := q.get()) is not None:
    print(line)
```

Ported to Go in the first month, the queue becomes a buffered channel and the sentinel becomes the nearest thing Go has to `None`:

```go
// lines sends each line of r on the returned channel, then "" to say it has finished.
func lines(r io.Reader) chan string {
	ch := make(chan string, 100) // a queue, big enough that the reader never waits
	go func() {
		sc := bufio.NewScanner(r)
		for sc.Scan() {
			ch <- sc.Text()
		}
		ch <- "" // sentinel: no more lines
	}()
	return ch
}
```

The Python prints five lines. The Go, with a loop that stops at `""`, prints two:

```text
host=db1
port=5432
```

A `string` cannot be `nil`, so the sentinel is the zero value, and the zero value is also a perfectly good line: the blank line before the replica section ends the stream, and the service runs without its replica. That is the visible bug, and Go Code Review Comments describes its shape under "In-Band Errors": a special value of the result's own type standing in for a signal, where Go code returns a second value instead (for a channel, `v, ok`). A reviewer leaves four more comments on the same ten lines. "Why 100?": the buffer is a guess, and it changes what a send means. "What happens if the caller stops reading?": after 100 lines the producer blocks forever. "Can the caller send on this?": the return type says yes. "Why is there a goroutine at all?": this is a generator, and since Go 1.23 the language has one that needs no goroutine.

This lesson is about choosing a channel's shape the way an experienced Go engineer does, and reading any `select` loop. It assumes the channel mechanics in [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials), the runtime internals in [actors, channels and CSP](/learn/systems/concurrency/actors-channels-and-csp), and the ownership rules from [goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes). Numbers were measured with Go 1.27.1 on a 32-thread Ryzen 9 9950X3D under WSL2.

## An unbuffered channel is a rendezvous

`queue.Queue.put` returns as soon as the item is in the queue. An unbuffered send returns when a receiver has taken the value. The specification's section on channel types says communication on an unbuffered channel "succeeds only when both a sender and receiver are ready", and the memory model's section on channel communication states the guarantee in both directions:

- "A send on a channel is synchronized before the completion of the corresponding receive from that channel."
- "A receive from an unbuffered channel is synchronized before the completion of the corresponding send on that channel."

Every channel has the first rule: whatever the sender wrote before sending, the receiver can see. Only an unbuffered channel has the second, and it is what makes the channel a rendezvous rather than a queue: when a send returns, the receiving goroutine has the value in hand. Effective Go's section on channels says unbuffered channels "combine communication—the exchange of a value—with synchronization—guaranteeing that two calculations (goroutines) are in a known state."

Two properties follow, and both are reasons to choose it. **Handoff**: a completed send means the work has an owner who is processing it, not that it sits in a buffer that dies with the process. **Backpressure**: the producer cannot get ahead of the consumer.

One producer sending three jobs to one worker that takes 10 ms per job, printing when each send returns:

```text
unbuffered:
  send 1 returned at 0s
  send 2 returned at 10ms
  send 3 returned at 20ms
capacity 3:
  send 1 returned at 0s
  send 2 returned at 0s
  send 3 returned at 0s
```

Trace the unbuffered run. At 0 ms the worker is parked in its receive, so send 1 completes at once. Send 2 finds nobody receiving and parks the producer until the worker, done with job 1 at 10 ms, receives it. Send 3 parks until 20 ms. The producer runs at the consumer's speed, which is the point. With a buffer of 3, every send lands in the buffer and returns at once; the producer has learned nothing about whether any job has started.

The Python reflex reads the API backwards. The `queue` documentation says that if `maxsize` is less than or equal to zero, the queue size is infinite. `make(chan T)` is capacity zero in the other sense: no queue at all.

```viz
{"type": "concurrency", "algorithm": "channels",
 "title": "A rendezvous, then a buffer",
 "caption": "Phase 1 is make(chan int): a send completes only when a receiver takes the value, so the sender moves at the receiver's pace. Phase 2 is make(chan int, 2): the sender runs two values ahead and then blocks; the buffer delays backpressure without removing it."}
```

## A buffer changes the meaning, not just the speed

The memory model's general rule covers every capacity: "The *k*th receive from a channel with capacity *C* is synchronized before the completion of the *k*+*C*th send on that channel." For C = 0 that is the rendezvous rule. For C = 3 it says send number 4 cannot complete until receive number 1 has, which is why a buffered channel works as a counting semaphore (Effective Go's channels section builds one), and why a completed send on a buffered channel tells you nothing about the receiver at all. Choosing a capacity is choosing a meaning:

| Capacity | What a completed send means | Typical use |
|---|---|---|
| 0 | A receiver has the value | Handoff of work or ownership; request and reply |
| 1 | There was room for one pending item | A result slot that must never block its sender; a coalescing wake-up |
| Exactly the number of sends | Nothing will ever block | A fan-out whose senders each send once (the leak fix in [goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes)) |
| N, a concurrency limit | One of N slots is taken | A semaphore (`errgroup`'s `SetLimit` is usually better) |
| "Big enough" | Nothing you can state | A guess: the opening's 100 |

Uber's Go style guide (one company's conventions, widely copied) has a section titled "Channel Size is One or None": channels should usually have a size of one or be unbuffered, and "Any other size must be subject to a high level of scrutiny": how the size was determined, what stops the channel filling up under load, and what happens to writers when it does. Google's Go style guide has no rule on buffer size; its "Local consistency" section lists "Usage of buffered channels in lieu of mutexes" as a choice a team may make for itself. Go Code Review Comments says nothing about it. The rule is one company's, with a good reason behind it, not the language's.

The capacity-one row pairs with a non-blocking send. A worker that rebuilds a cache whenever something changes does not want one wake-up per change:

```go
// Notify never blocks. If a wake-up is already pending, this one merges into it.
func (n *Notifier) Notify() {
	select {
	case n.ch <- struct{}{}:
	default:
	}
}
```

With a capacity of one, a thousand `Notify` calls during one rebuild leave exactly one wake-up pending, and no caller ever blocks. The size is a statement: "there is news", not "here are a thousand items of news".

A larger buffer is justified when a comment can state its reason: the exact number of sends, a semaphore's limit, or a measured burst that a consumer which is faster *on average* can absorb. A buffer cannot absorb a consumer that is slower on average; it only delays the moment the producer finds out, and every item in it is latency, memory, and work lost on a restart. What to do when a queue fills (block, drop or shed) is the subject of [concurrency in production](/learn/go/concurrency/concurrency-in-production).

## `close`: the end of the stream, told to everyone

Go's end-of-stream marker is out of band: `close`. After `close(ch)`, receives drain whatever is buffered and then return the zero value at once; the two-value form `v, ok := <-ch` reports `ok == false` for those, and `for v := range ch` ends. The memory model says the close "is synchronized before a receive that returns a zero value because the channel is closed", so everything the producer did before closing is visible to every receiver that sees the end.

"Every receiver" is the second use of `close`: it is a broadcast. A send wakes one receiver; a close wakes all of them, present and future, which is why `done` channels and `ctx.Done()` are closed rather than sent on. Who may close (the single sender, once) is settled in [goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes).

Here is every operation on every state of a channel, with the column that matters inside a `select`:

| Operation | nil channel | open channel | closed channel | As a `select` case |
|---|---|---|---|---|
| `ch <- v` | blocks forever | blocks until a receiver (unbuffered) or room | **panics** | nil: never chosen; closed: chosen, and panics |
| `<-ch`, `v, ok := <-ch` | blocks forever | blocks until a value | drains the buffer, then zero value and `ok == false` at once | nil: never chosen; closed: always ready |
| `close(ch)` | **panics** | succeeds | **panics** | not a case |

The opening, fixed with what we have so far: the end is a close, the consumer ranges, the return type is receive-only, and a consumer that stops early closes `done`:

```go
// lines sends each line of r on the returned channel and closes it after the
// last one. It stops early, and still closes, when done is closed.
func lines(done <-chan struct{}, r io.Reader) <-chan string {
	out := make(chan string)
	go func() {
		defer close(out)
		sc := bufio.NewScanner(r)
		for sc.Scan() {
			select {
			case out <- sc.Text():
			case <-done:
				return
			}
		}
	}()
	return out
}
```

It delivers all five lines, the blank one included. It is correct, and it is still not what a reviewer approves; the section on iterators says why.

## `select`: what it chooses, and when

A `select` evaluates every case's channel and value expressions once, on entry. Then, in the specification's words: "If one or more of the communications can proceed, a single one that can proceed is chosen via a uniform pseudo-random selection. Otherwise, if there is a default case, that case is chosen." Without a `default` it blocks until a case can proceed.

The random choice is deliberate: if `select` took the first ready case, a busy channel written first would starve every case after it. Measured over 100,000 selects with both cases always ready, the first case won between 49,830 and 50,249 times per run: a coin toss. The price of fairness is that `select` has no priority, which surprises everyone who writes the stop case first and assumes it wins:

```go
select {
case <-done:
	return handled
case <-work:
	handled++
}
```

With `done` already closed and work always available, this loop handled one more item on average after `done` was closed, and up to 13 in one of 10,000 runs. Harmless, unless that work is a write that must not happen. When a case must win, check it on its own first, with a non-blocking `select`:

```go
select {
case <-done:
	return handled
default:
}
select {
case <-done:
	return handled
case <-work:
	handled++
}
```

That version handled nothing after `done` closed, in every run. The next lesson's `ctx.Err()` check between units of work is the same idea with a context.

### `default`: try once, and the busy-wait it invites

A `default` case makes a `select` non-blocking: try these operations, and if none can proceed right now, do something else. `Notify` above is the canonical use. In a loop, though, `default` turns waiting into spinning:

```go
// pollEvents is the busy-wait: default makes every select return at once.
func pollEvents(events <-chan string, stop <-chan struct{}) {
	for {
		select {
		case e := <-events:
			fmt.Println(e)
		case <-stop:
			return
		default:
		}
	}
}
```

Measured over one second with no events, this loop used **1.004 s of CPU in 1.001 s** of waiting, a whole core; the same loop without `default` used none, because a goroutine parked in `select` costs nothing until a case is ready. staticcheck flags the empty form:

```text
$ staticcheck .
busy_wait.go:25:3: should not have an empty default case in a for+select loop; the loop will spin (SA5004)
```

It does not flag a `default` that sleeps for a millisecond, which is the same bug at a lower rate: the polling the second exercise of [goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes) removed. A loop with nothing to do should block.

### nil channels switch a case off

The specification's section on channel types: "A nil channel is never ready for communication." So a `select` case on a nil channel is never chosen, and a channel variable becomes a switch. Merging two streams in one goroutine needs it, because a closed channel is the opposite of nil: always ready.

```go
// merge forwards every value from a and b to the returned channel, in the
// order they arrive, and closes it once both inputs are closed. (A done case
// is left out to keep the point visible; the pipeline example has one.)
func merge(a, b <-chan int) <-chan int {
	out := make(chan int)
	go func() {
		defer close(out)
		for a != nil || b != nil {
			select {
			case v, ok := <-a:
				if !ok {
					a = nil // closed: a nil channel is never ready, so this case is off
					continue
				}
				out <- v
			case v, ok := <-b:
				if !ok {
					b = nil
					continue
				}
				out <- v
			}
		}
	}()
	return out
}
```

Trace `merge` with `a` sending 1, 2, 3 and `b` sending 10, 20:

| Step | `a` | `b` | Ready cases | Chosen | Effect |
|---|---|---|---|---|---|
| 1–4 | open | open | whichever has a value | random | forward 1, 10, 2, 20 (one possible order) |
| 5 | open | closed | `b` (closed: always ready), and `a` once 3 is sent | `b` | `ok == false`: set `b = nil` |
| 6 | open | nil | `a` | `a` | forward 3 |
| 7 | closed | nil | `a` | `a` | `ok == false`: set `a = nil` |
| 8 | nil | nil | none: the loop condition is false | | `close(out)` |

Without the `nil` assignments, step 5 onwards is a spin: the closed channel's case is ready on every iteration. A loop that only recorded "a is done" and carried on selected the closed channel 3.1 to 3.3 million times in the 100 ms it waited for the other input.

### Leaving a `for`-`select` loop

`break` inside a `select` leaves the `select`, not the loop around it: the specification's section on break statements says it terminates "the innermost "for", "switch", or "select" statement". This shutdown path prints "stopping" forever:

```go
// forward copies jobs to out until stop is closed. It never stops: break
// leaves the select, and the loop goes round again.
func forward(jobs <-chan string, out chan<- string, stop <-chan struct{}) {
	for {
		select {
		case j := <-jobs:
			out <- j
		case <-stop:
			fmt.Println("stopping")
			break
		}
	}
}
```

```text
$ staticcheck .
loop_exit.go:16:4: ineffective break statement. Did you mean to break out of the outer loop? (SA4011)
```

staticcheck flags a `break` that ends a case; checked here, it misses one inside an `if` within the case. The usual fix is structural: make the loop the whole function and `return`. When code must run after the loop, break a label:

```go
loop:
	for {
		select {
		case j := <-jobs:
			out <- j
			n++
		case <-stop:
			break loop
		}
	}
	fmt.Println("forwarded", n)
```

Reviewers prefer `return`.

## Timeouts: per wait, per silence, or per operation

A timeout in a `select` is a case on a channel that becomes ready later. There are three ways to make one, and they mean different things. `time.After(d)` returns a channel that receives once, after `d`. For a single wait it is the right tool:

```go
select {
case r := <-replies:
	return r, nil
case <-time.After(2 * time.Second):
	return Reply{}, errTimeout
}
```

Older advice says to avoid it, because before Go 1.23 its timer was not garbage collected until it fired. The `time.After` documentation now says that as of Go 1.23 the collector can recover unreferenced, unstopped timers, and "There is no reason to prefer NewTimer when After will do."

In a loop it is a different matter, because `time.After` is called again every time the `select` is entered:

```go
// collectAfter means to stop after limit, but time.After runs again on every
// iteration, so each message starts a new limit: it stops after limit of silence.
func collectAfter(msgs <-chan string, limit time.Duration) []string {
	var got []string
	for {
		select {
		case m := <-msgs:
			got = append(got, m)
		case <-time.After(limit):
			return got
		}
	}
}
```

Each message starts a fresh timer, so this is an idle timeout. Fed a heartbeat every 9 ms with a 50 ms limit, it was still collecting a second later and would have collected forever. If the limit is meant to bound the whole loop, create the timer once, before it:

```go
var got []string
t := time.NewTimer(limit)
defer t.Stop()
for {
	select {
	case m := <-msgs:
		got = append(got, m)
	case <-t.C:
		return got
	}
}
```

That version returned after 50 ms with 5 messages. If an idle timeout *is* what you want, one timer reset after each message says so and allocates nothing per message:

```go
for {
	select {
	case m := <-msgs:
		got = append(got, m)
		t.Reset(idle)
	case <-t.C:
		return got
	}
}
```

Measured per iteration: a `select` with `time.After` cost 203 to 212 ns, **248 bytes and 3 allocations**; a reused timer with `Reset` cost 119 to 133 ns and nothing. Go 1.23 also made this `Reset` safe: timer channels became unbuffered, and the `Timer.Reset` documentation guarantees that no receive after `Reset` returns a value from the previous setting, so the stop-and-drain dance older code does first is dead weight. Go 1.23 applied that only to modules whose `go` line said 1.23 or later; the Go 1.27 release notes say timer channels are now always synchronous. Checked here: built with Go 1.27, a module that declares `go 1.22` gets no stale tick after `Reset`, and `GODEBUG=asynctimerchan=1`, the old escape hatch, is a fatal error at start-up. [Concurrency in production](/learn/go/concurrency/concurrency-in-production) covers timers in long-running loops.

The third way is a context deadline (`context.WithTimeout`) and a case on `ctx.Done()`. It differs from a timer in that it travels: a timer bounds this loop; a deadline in a context also bounds every call the loop makes with that context, down the stack. [Context and cancellation](/learn/go/concurrency/context-and-cancellation) is about that.

| | `time.After` in the loop | One `Timer`, created before the loop | One `Timer`, `Reset` per event | Context deadline |
|---|---|---|---|---|
| What it bounds | Silence since the last event | The whole loop | Silence since the last event | The whole operation, callees included |
| Per iteration | 3 allocations, 248 B | Nothing | Nothing | Nothing |
| Says what it means | No: reads like a total limit | Yes | Yes | Yes |
| Before Go 1.23 | Each timer held until it fired | `Stop` needed to free it early | Stop and drain before `Reset` | Same as now |

## Direction in the signature

`<-chan T` can only be received from and `chan<- T` only sent to; a bidirectional `chan T` converts to either implicitly, so the function that makes a channel keeps full access and hands out the half each party needs. Google's Go style best practices, "Channel direction": "Specify channel direction where possible", because the compiler then catches simple errors, and "It also helps to convey a measure of ownership to the type." The opening's `chan string` return type let the consumer do anything. With `<-chan int`, a consumer that tries to feed the producer's channel does not compile:

```go fails
func main() {
	done := make(chan struct{})
	defer close(done)
	ids := emit(done, 1, 2, 3)
	ids <- 4 // the consumer tries to add work of its own
}
```

```text
./directions.fails.go:23:2: invalid operation: cannot send to receive-only channel <-chan int ids (variable of type <-chan int)
```

Read a signature the way a reviewer does: `func emit(done <-chan struct{}, ids ...int) <-chan int` says `emit` only listens to `done`, owns the channel it returns, and is the one that closes it.

## Pipelines: stages, fan-out, fan-in, and stopping short

The Go blog post ["Go Concurrency Patterns: Pipelines and cancellation"](https://go.dev/blog/pipelines) (Sameer Ajmani, 2014) defines a pipeline as "a series of stages connected by channels, where each stage is a group of goroutines running the same function", and gives two guidelines every stage follows: "stages close their outbound channels when all the send operations are done", and "stages keep receiving values from inbound channels until those channels are closed or the senders are unblocked". Here is a pipeline that looks up records by id: `emit` produces ids, `lookup` fans out to four workers that each have their own output, and `merge` fans those back in.

```mermaid
flowchart LR
    E[emit] --> W["lookup: 4 workers"]
    W --> M["merge: 4 copiers and a closer"]
    M --> C["find: the consumer"]
    C -. "return closes done" .-> E
    C -. "return closes done" .-> W
    C -. "return closes done" .-> M
```

```go
// merge fans in: it copies every input to one channel, which it closes once
// every copier has returned.
func merge(done <-chan struct{}, ins ...<-chan Record) <-chan Record {
	out := make(chan Record)
	var wg sync.WaitGroup
	for _, in := range ins {
		wg.Go(func() {
			for r := range in {
				select {
				case out <- r:
				case <-done:
					return
				}
			}
		})
	}
	go func() {
		wg.Wait() // no copier can send on out any more
		close(out)
	}()
	return out
}
```

Fan-out is several goroutines receiving from one channel: each value goes to exactly one of them, so work spreads without a dispatcher. Fan-in is the reverse, and it is where the close rule bites: four copiers send on `out`, none can know it is the last, so a separate goroutine waits for all of them and closes once.

Every send sits in a `select` with `done`, and that is the half of the design the blog post spends its second half on. Its section "Stopping short" names the problem: a consumer that returns early leaves the upstream senders blocked forever, and, as the post puts it, "Goroutines are not garbage collected; they must exit on their own." This consumer returns as soon as it finds the record it wants:

```go
// find returns the first record named want. Returning closes done, which
// every stage selects on, so the whole pipeline winds down behind it.
func find(ids []int, want string) (Record, bool) {
	done := make(chan struct{})
	defer close(done)
	for r := range merge(done, lookup(done, emit(done, ids...), 4)...) {
		if r.Name == want {
			return r, true
		}
	}
	return Record{}, false
}
```

Measured over 1,000 calls that each find their record early in 1,000 ids: without the `defer close(done)`, **10,000 goroutines** were left behind, ten per call (the emitter, four workers, four copiers and the closer, each parked on a send or in `Wait`); with it, none. A buffer does not fix this: a stage does not know how many values it will send, so no buffer size proves that its sends cannot block. The post's section "Explicit cancellation" arrives at `done` for the same reason. In code that already has a context, `ctx.Done()` is the `done` channel, which is how the first exercise is written. A function that fans out and needs the first error to cancel the rest is better written with `errgroup` ([errgroup and bounded parallelism](/learn/go/concurrency/errgroup-and-bounded-parallelism)); hand-built pipelines are for streams.

Is a pipeline worth it? Each stage boundary costs a channel handoff of about 100 ns (below), so a stage must do much more than that per item to pay its way: a network call, a disk read, a hash of a large file. A pipeline of stages that each add one to an integer is a `for` loop with a hundredfold overhead and three new ways to leak.

## Iterators, not generator goroutines

The fixed `lines` above is correct and still draws a comment, because it is a Python generator wearing a goroutine. Every caller must remember `done`, every element crosses a channel, and the goroutine exists only to suspend a loop between values. Since Go 1.23, `range` accepts functions, and the `iter` package names the shape:

```go
// Lines yields each line of r. The scan runs in the caller's goroutine, one
// line per loop iteration, and stops when the caller's loop stops.
func Lines(r io.Reader) iter.Seq[string] {
	return func(yield func(string) bool) {
		sc := bufio.NewScanner(r)
		for sc.Scan() {
			if !yield(sc.Text()) {
				return
			}
		}
	}
}
```

The body of the caller's `for line := range Lines(r)` loop becomes the `yield` function. When the body `break`s or `return`s, `yield` returns `false`, and `Lines` returns. No goroutine is left behind, no `done` can be forgotten, and no channel is involved. Measured: a generator goroutine without a `done`, whose consumer stopped early, left **one goroutine per call** behind (1,000 after 1,000 calls); the iterator left none. Per element, the channel generator cost 140 to 158 ns and the iterator 0.8 ns, the same as the plain call it wraps: `go build -gcflags=-m` shows the compiler inlining the iterator and the loop body into the caller. When a consumer genuinely needs to pull values one at a time (merging two sorted sequences, say), `iter.Pull` turns an iterator into a `next` and `stop` pair; it cost 45 to 47 ns per element, and its documentation says `stop` must be called if you do not read to the end, typically with `defer stop()`. A real `Lines` would also report the scanner's error; [generics in practice](/learn/go/errors-and-types/generics-in-practice) covers iterator design.

Channels remain the tool when the producer must genuinely run concurrently with the consumer: it waits on I/O while the consumer computes, or several producers feed one consumer. Suspending a loop is not concurrency.

## What channels cost

Measured with `testing.Benchmark` (default `GOMAXPROCS`, three runs), one value handed from a producer to a consumer that doubles it:

| Transfer | Per value |
|---|---|
| Function call (not inlined) | 0.8 ns |
| Mutex-protected slice, push and pop, one goroutine | 23–26 ns |
| Buffered channel, capacity 128, two goroutines | 28–29 ns |
| Buffered channel, capacity 1 | 71–73 ns |
| Unbuffered channel, two goroutines | 95–102 ns |
| Unbuffered request and reply (round trip) | 184–191 ns |

An unbuffered handoff costs over a hundred function calls, because it parks one goroutine and schedules another for every value. That is nothing next to a network call and ruinous next to arithmetic. "Don't communicate by sharing memory, share memory by communicating" is the first of the Go Proverbs; the third draws the line more precisely: "Channels orchestrate; mutexes serialize." Use a channel when what moves is ownership or an event: work handed to a worker, a result handed back, a signal to stop. When goroutines take turns at one piece of state, a mutex is simpler and cheaper; [sharing memory safely](/learn/go/concurrency/sharing-memory-safely) is about that half.

## What the community settled on, and where it still argues

Settled, and written down: the sender closes, and a close is the end of a stream (the specification's section on close; Effective Go); direction in signatures (Google's best practices, "Channel direction"); every blocking send in a stage selects on a cancellation signal (the pipelines post); and `select` is not a priority queue (the specification's uniform choice).

Still argued:

- **Buffer size.** Uber says one or none, and is often quoted as if that were the language's rule; Google's guide leaves buffered channels to local style. The serious dissent comes from code that buffers to an exact count, such as a fan-out's result channel with one slot per sender, which the rule's own wording allows once you can say how the size was determined. This course's position: zero by default; one for a result slot or a coalescing signal; any other number only with a comment that says where it comes from and what happens when the buffer is full.
- **Channels in exported APIs.** One camp returns `<-chan T` from libraries because channels compose with `select`. The other follows Go Code Review Comments, "Synchronous Functions": return results and let the caller add concurrency. The standard library mostly sides with the second (`bufio.Scanner`, `sql.Rows`, and iterators in `maps` and `slices`), and uses channels where the API is an event a caller will `select` on (`ctx.Done()`, `Timer.C`, `signal.Notify`). This course's position: expose an iterator, a callback or a blocking call for a sequence of values, and a channel only for an event the caller needs in a `select`.

## When to break the rule

- **Fire-and-forget signals.** A non-blocking send that drops when the receiver is busy (the `Notify` shape, or a metrics channel with a "dropped" counter) gives up "every send is handled" on purpose. Say so in a comment and count the drops.
- **Bursty producers with a measured average.** A larger buffer is right when the producer is bursty, the consumer is faster on average, and you know the burst size; the comment names the measurement.
- **A generator whose producer blocks on I/O.** If producing the next value means waiting on the network while the consumer works on the last one, a goroutine and a channel buy real overlap. Keep the `done`.
- **`default` in a loop that has other work.** A loop that must do something every iteration (render a frame, flush a batch) may poll a channel with `default`; it is a busy-wait only when the loop has nothing else to do.

## How it fails in production

**A pipeline leaks when its consumer returns early.** Symptom: goroutine count and memory climb with traffic; the goroutine profile shows thousands parked in `chan send` inside stage functions, and a group in `sync.WaitGroup.Wait` inside a fan-in closer. Diagnosis: a consumer that returns on its first match or first error without closing `done` or cancelling its context, or a stage whose send or receive is not in a `select`. Fix: every blocking operation in every stage selects on `ctx.Done()`, and the consumer cancels on every return path with `defer`. The first exercise is this bug.

**A large buffer hides a slow consumer until it doesn't.** Symptom: end-to-end latency rises smoothly for minutes, then producers stall all at once; after a restart, the work that was queued is gone. Diagnosis: `len(ch)` exported as a gauge (racy, but fine for a metric) sits at `cap(ch)`; the consumer's average rate is below the producer's. Fix: a faster consumer or more of them, a smaller buffer so backpressure arrives early, and an explicit choice between blocking and shedding.

**An idle service pegs a core.** Symptom: one core at 100% with no traffic; a CPU profile shows `runtime.selectgo` on top. Diagnosis: a `for`-`select` with an empty `default`, or a merge loop on a closed channel that was never set to `nil`. Fix: remove the `default`, set closed inputs to `nil`, and run staticcheck (SA5004) in CI.

**A deadline that never fires.** Symptom: a batch job with a "five-minute limit" runs for hours whenever its input trickles. Diagnosis: `time.After(limit)` inside the receive loop, so every message restarts the limit. Fix: one timer before the loop, or a context deadline that also reaches the calls inside it.

**Shutdown hangs.** Symptom: the process logs "stopping" and never exits; a goroutine dump shows the loop still running. Diagnosis: `break` inside a `select`. Fix: `return`, or a labelled `break`; SA4011 catches the plainest form.

## What a reviewer flags

- **A sentinel value marking the end of a stream.** Fix: `close` it and `range` over it.
- **A buffer size with no stated reason.** Fix: zero, one, or a comment that names the count and the behaviour when full.
- **A bidirectional `chan T` in a signature.** Fix: `<-chan T` or `chan<- T`.
- **A send or receive in a stage with no `select` on `done` or `ctx.Done()`.** Fix: put every blocking operation in a `select` with the stop signal.
- **A `default` case in a loop with nothing else to do.** Fix: block.
- **`break` inside `select`, meant to leave the loop.** Fix: `return`, or a labelled `break`.
- **`time.After` inside a loop.** Fix: one timer outside the loop for a total limit, or a reused timer with `Reset` for an idle limit.
- **A stop case written first "so it wins".** Fix: a separate non-blocking check.
- **A goroutine and a channel used as a generator.** Fix: `iter.Seq`.

## Exercises

The first exercise runs its tests in `testing/synctest` bubbles, as the previous lesson's did: time is simulated, and a goroutine still blocked when the test ends fails it with its stack. It uses only `ctx.Done()` from the `context` package, which the next lesson covers in full. The second needs no clock: it counts the bytes your code reads.

```exercise
id: grep-stage-stops
title: "Fix it: a pipeline stage that outlives its consumer"
prompt: |
  `Grep` is a stage in a log-search pipeline: several workers take lines
  from `in` and pass on the ones that contain `pattern`. With a consumer
  that reads every match, it works. The search endpoint that uses it does
  not read every match: it cancels `ctx` as soon as it has enough results
  and stops reading. Every such request leaves workers behind, parked on a
  send nobody will receive; and when the upstream stage goes quiet without
  closing `in`, cancelling does not reach the workers waiting on it either.

  Fix `Grep` so that cancelling `ctx` makes every worker return promptly,
  whether it is waiting for its next line or waiting to hand over a match,
  and the output channel is still closed once they have all returned. A
  consumer that reads to the end and never cancels must see the same
  results as before.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"strings"
    	"sync"
    )

    // Grep starts workers goroutines that read lines from in and send each line
    // containing pattern on the returned channel, in no particular order. The
    // channel is closed once every worker has returned.
    func Grep(ctx context.Context, in <-chan string, pattern string, workers int) <-chan string {
    	out := make(chan string)
    	var wg sync.WaitGroup
    	for range workers {
    		wg.Go(func() {
    			for line := range in {
    				if strings.Contains(line, pattern) {
    					out <- line
    				}
    			}
    		})
    	}
    	go func() {
    		wg.Wait()
    		close(out)
    	}()
    	return out
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"runtime"
    	"slices"
    	"testing"
    	"testing/synctest"
    	"time"
    )

    // Each test runs in a synctest bubble: time is simulated, and the bubble
    // knows every goroutine the code starts.

    // finite sends lines on the returned channel, then closes it.
    func finite(lines ...string) <-chan string {
    	ch := make(chan string)
    	go func() {
    		defer close(ch)
    		for _, l := range lines {
    			ch <- l
    		}
    	}()
    	return ch
    }

    // endless sends lines on the returned channel over and over, like a log that
    // never ends, until ctx is cancelled; then it closes the channel.
    func endless(ctx context.Context, lines ...string) <-chan string {
    	ch := make(chan string)
    	go func() {
    		defer close(ch)
    		for {
    			for _, l := range lines {
    				select {
    				case ch <- l:
    				case <-ctx.Done():
    					return
    				}
    			}
    		}
    	}()
    	return ch
    }

    // leftovers lets every goroutine that can still finish do so (a simulated
    // day passes), then reports how many goroutines are still blocked.
    func leftovers(before int) int {
    	time.Sleep(24 * time.Hour)
    	synctest.Wait()
    	return runtime.NumGoroutine() - before
    }

    // closed reports whether ch is closed, without waiting.
    func closed(ch <-chan string) bool {
    	select {
    	case _, ok := <-ch:
    		return !ok
    	default:
    		return false
    	}
    }

    func TestSendsEveryMatchingLine(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		in := finite("GET /a", "POST /b", "GET /c", "DELETE /d", "GET /e")
    		var got []string
    		for line := range Grep(context.Background(), in, "GET", 3) {
    			got = append(got, line)
    		}
    		slices.Sort(got)
    		if want := []string{"GET /a", "GET /c", "GET /e"}; !slices.Equal(got, want) {
    			t.Errorf("Grep sent %q, want %q", got, want)
    		}
    		if n := leftovers(before); n != 0 {
    			t.Errorf("goroutines still blocked after the output was drained: %d, want 0", n)
    		}
    	})
    }

    func TestClosesTheOutputWhenTheInputIsEmpty(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		n := 0
    		for range Grep(context.Background(), finite(), "GET", 2) {
    			n++
    		}
    		if n != 0 {
    			t.Errorf("Grep sent %d lines from an empty input, want 0", n)
    		}
    	})
    }

    func TestLeavesNothingRunningWhenTheConsumerStopsEarly(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		ctx, cancel := context.WithCancel(context.Background())
    		out := Grep(ctx, endless(ctx, "GET /a", "POST /b"), "GET", 4)
    		<-out
    		<-out // the consumer has what it needs: it cancels and stops reading
    		cancel()
    		if n := leftovers(before); n != 0 {
    			t.Errorf("goroutines still blocked a day after cancel: %d, want 0 (who will receive the matches the workers are holding?)", n)
    		}
    		if !closed(out) {
    			t.Error("the output channel is still open after cancel; want it closed once the workers have returned")
    		}
    	})
    }

    func TestStopsWaitingForInputThatNeverComes(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		ctx, cancel := context.WithCancel(context.Background())
    		in := make(chan string) // an upstream stage that has gone quiet and never closes
    		out := Grep(ctx, in, "GET", 4)
    		time.Sleep(time.Second)
    		cancel()
    		synctest.Wait() // no simulated time passes: only what cancel set in motion runs
    		if !closed(out) {
    			t.Error("the output channel is still open right after cancel; want every worker to return as soon as ctx is cancelled, even with no input")
    		}
    		if n := leftovers(before); n != 0 {
    			t.Errorf("goroutines still blocked a day after cancel: %d, want 0 (the input never closes: what else can wake a worker?)", n)
    		}
    	})
    }
hints:
  - "A worker can block in two places: receiving from `in` and sending on `out`. Cancellation has to be able to wake it in both."
  - "`for line := range in` wakes only for a value or a close. A `for` around a `select` on `in` and `ctx.Done()` wakes for either; `line, ok := <-in` tells you when `in` was closed."
  - "The send needs the same shape: a `select` between `out <- line` and `<-ctx.Done()`. A bigger buffer only moves the point at which the workers block."
```

```exercise
id: log-entries-iterator
title: "Make it idiomatic: an iterator, not a generator goroutine"
prompt: |
  `FirstErrors` reads a log through `entries`, a parser written the way a
  Python generator is: a goroutine scans the reader and sends each entry on
  a channel, and a `done` channel stops it when the caller has enough.
  Every test passes. A reviewer still asks for a change: nothing here runs
  concurrently, so the goroutine and the channel are only there to suspend
  a loop between values. Measured on this course's machine, a channel
  generator cost 140 to 158 ns per element against 0.8 ns for an iterator,
  and every caller has to remember `done`.

  Rewrite `entries` as an iterator, a function returning `iter.Seq[entry]`
  that `FirstErrors` ranges over, so that the scan runs in the caller's
  goroutine and stops as soon as the caller's loop does. Keep it lazy:
  `FirstErrors` must still read no more of the log than it needs.

  Done when the tests still pass and the checks are quiet: this exercise
  forbids `go` statements (and `wg.Go`) and the `chan` keyword in your file.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"bufio"
    	"io"
    	"strings"
    )

    type entry struct {
    	Level   string
    	Message string
    }

    // entries parses r one line at a time, the way a Python generator would: a
    // goroutine sends each entry on the returned channel and closes it at the end
    // of r. It stops early when done is closed.
    func entries(done <-chan struct{}, r io.Reader) <-chan entry {
    	out := make(chan entry)
    	go func() {
    		defer close(out)
    		sc := bufio.NewScanner(r)
    		for sc.Scan() {
    			level, msg, _ := strings.Cut(sc.Text(), " ")
    			select {
    			case out <- entry{level, msg}:
    			case <-done:
    				return
    			}
    		}
    	}()
    	return out
    }

    // FirstErrors returns the messages of the first n ERROR lines in the log r,
    // reading no more of r than it needs to find them.
    func FirstErrors(r io.Reader, n int) []string {
    	if n <= 0 {
    		return nil
    	}
    	done := make(chan struct{})
    	defer close(done)
    	var msgs []string
    	for e := range entries(done, r) {
    		if e.Level != "ERROR" {
    			continue
    		}
    		msgs = append(msgs, e.Message)
    		if len(msgs) == n {
    			break
    		}
    	}
    	return msgs
    }
test_file:
  go: |
    package exercise

    import (
    	"fmt"
    	"io"
    	"slices"
    	"strings"
    	"testing"
    )

    // countingReader counts the bytes read through it.
    type countingReader struct {
    	r io.Reader
    	n int
    }

    func (c *countingReader) Read(p []byte) (int, error) {
    	n, err := c.r.Read(p)
    	c.n += n
    	return n, err
    }

    // bigLog is 20,000 lines of log with ERROR lines at 3, 6 and 9, then every 1,000.
    func bigLog() string {
    	var b strings.Builder
    	for i := 1; i <= 20_000; i++ {
    		if i%1000 == 0 || i == 3 || i == 6 || i == 9 {
    			fmt.Fprintf(&b, "ERROR request %d failed\n", i)
    		} else {
    			fmt.Fprintf(&b, "INFO request %d served in 12ms\n", i)
    		}
    	}
    	return b.String()
    }

    func TestReturnsTheFirstNErrorsInOrder(t *testing.T) {
    	log := "INFO started\nERROR disk full\nWARN slow\nERROR timeout\nERROR refused\n"
    	got := FirstErrors(strings.NewReader(log), 2)
    	if want := []string{"disk full", "timeout"}; !slices.Equal(got, want) {
    		t.Errorf("FirstErrors(log, 2) = %q, want %q", got, want)
    	}
    }

    func TestReturnsFewerWhenTheLogRunsOut(t *testing.T) {
    	log := "ERROR disk full\nINFO ok\n"
    	got := FirstErrors(strings.NewReader(log), 5)
    	if want := []string{"disk full"}; !slices.Equal(got, want) {
    		t.Errorf("FirstErrors(log, 5) = %q, want %q", got, want)
    	}
    }

    func TestHandlesEmptyLinesAndAnEmptyLog(t *testing.T) {
    	if got := FirstErrors(strings.NewReader(""), 3); len(got) != 0 {
    		t.Errorf("FirstErrors(\"\", 3) = %q, want none", got)
    	}
    	log := "\nERROR\n\nERROR out of memory\n"
    	got := FirstErrors(strings.NewReader(log), 3)
    	if want := []string{"", "out of memory"}; !slices.Equal(got, want) {
    		t.Errorf("FirstErrors(log, 3) = %q, want %q", got, want)
    	}
    }

    func TestZeroErrorsReadsNothing(t *testing.T) {
    	r := &countingReader{r: strings.NewReader(bigLog())}
    	if got := FirstErrors(r, 0); len(got) != 0 {
    		t.Errorf("FirstErrors(log, 0) = %q, want none", got)
    	}
    	if r.n != 0 {
    		t.Errorf("FirstErrors(log, 0) read %d bytes, want 0", r.n)
    	}
    }

    func TestStopsReadingOnceItHasEnough(t *testing.T) {
    	log := bigLog()
    	r := &countingReader{r: strings.NewReader(log)}
    	got := FirstErrors(r, 3)
    	if want := []string{"request 3 failed", "request 6 failed", "request 9 failed"}; !slices.Equal(got, want) {
    		t.Errorf("FirstErrors(log, 3) = %q, want %q", got, want)
    	}
    	if r.n > 64<<10 {
    		t.Errorf("FirstErrors(log, 3) read %d of the log's %d bytes, want at most 64 KiB: the first three errors are in the first 300 bytes", r.n, len(log))
    	}
    }
forbid:
  - pattern: '\bchan\b'
    message: "A channel is the generator's machinery. An iterator hands each entry to the caller's loop by calling yield, with no channel in between."
  - pattern: '\bgo\s+(func\b|[A-Za-z_][A-Za-z0-9_.]*\()|\.Go\('
    message: "No goroutine is needed: an iter.Seq runs in the caller's goroutine, one element per call to yield."
hints:
  - "An `iter.Seq[entry]` is a `func(yield func(entry) bool)`. The loop that scanned and sent becomes a loop that scans and calls `yield`."
  - "When the caller's loop breaks, `yield` returns false. Return at that point and the scan stops: no `done` channel is needed."
  - "`FirstErrors` changes only in how it calls `entries`: `for e := range entries(r)`."
```

## Senior signals

- You choose a channel's capacity for its meaning (zero for a handoff, one for a slot or a coalescing signal, anything else with a stated reason), and can cite the memory-model rule behind it.
- You end streams with `close`, never a sentinel, and use a close as the broadcast behind stop signals.
- You read a `select` knowing that the choice is random, that a nil channel's case is off and a closed channel's is always on, and that `break` leaves only the `select`.
- You pick a timeout by what it bounds: one timer for a total limit, a reset timer for silence, a context deadline when callees must stop too.
- You build pipeline stages that close their outputs and select on cancellation at every blocking operation, and you close a fan-in channel from one goroutine that waits for all the senders.
- You replace generator goroutines with `iter.Seq`, and keep channels for producers that genuinely run concurrently with their consumers.
- You know a channel handoff costs about 100 ns against under 1 ns for a call, and use a mutex for shared state.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```go
    ch := make(chan int, 1)
    ch <- 1
    close(ch)
    v, ok := <-ch
    w, ok2 := <-ch
    fmt.Println(v, ok, w, ok2)
    ```
  options: ["`0 false 0 false`", "It deadlocks on the second receive", "`1 true 0 false`", "It panics: receive from closed channel"]
  answer: 2
  explanation: >-
    Closing a channel does not discard what is buffered: receives drain the buffer first, so the first receive returns 1 with ok true. Once the buffer is empty, a receive on a closed channel returns the zero value with ok false at once, every time. Receiving from a closed channel never panics or blocks; only sending on it or closing it again panics.
- q: |-
    `b` holds one value and `a` was never made. What does this print?

    ```go
    var a chan int // never made: nil
    b := make(chan int, 1)
    b <- 7
    select {
    case v := <-a:
    	fmt.Println("a", v)
    case v := <-b:
    	fmt.Println("b", v)
    }
    ```
  options: ["`b 7`, on every run", "It panics: receive from nil channel", "`a 0` or `b 7`, at random", "It deadlocks, because a never becomes ready"]
  answer: 0
  explanation: >-
    A nil channel is never ready, so its case can never be chosen, and select picks among ready cases only; the b case is ready, so it runs every time. The random choice applies only when several cases are ready. Receiving from a nil channel blocks rather than panics, and select blocks only when no case at all is ready. Setting a channel variable to nil is how a loop switches a case off.
- q: |-
    Messages arrive on `msgs` every 9 ms, forever. How long does `collectAfter(msgs, 50*time.Millisecond)` take to return?

    ```go
    func collectAfter(msgs <-chan string, limit time.Duration) []string {
    	var got []string
    	for {
    		select {
    		case m := <-msgs:
    			got = append(got, m)
    		case <-time.After(limit):
    			return got
    		}
    	}
    }
    ```
  options: ["About 9 ms, when the first message arrives", "About 59 ms, the limit plus one message", "About 50 ms, the limit it was given", "It never returns while messages keep coming"]
  answer: 3
  explanation: >-
    time.After is evaluated each time the select is entered, so every message starts a new 50 ms timer; the timeout fires only after 50 ms with no message, which never happens at one message every 9 ms. Measured, it was still collecting after a second. A total limit needs one timer created before the loop; an idle limit is better written as one timer reset after each message, which also saves 3 allocations per iteration.
- q: |-
    A reviewer reads this pipeline stage. Which change do they ask for?

    ```go
    func square(in <-chan int) <-chan int {
    	out := make(chan int, 100)
    	go func() {
    		for n := range in {
    			out <- n * n
    		}
    	}()
    	return out
    }
    ```
  options: ["Return `chan int` so a consumer can close it when it is finished", "Replace the channel with a mutex-protected slice of the results", "Close `out` when `in` ends, and select on a done channel at the send", "Raise the buffer to 1,000 so the stage never blocks its producer"]
  answer: 2
  explanation: >-
    The stage never closes out, so a consumer that ranges over it blocks forever after the last value, and its send has no stop signal, so a consumer that returns early leaves the goroutine parked once the buffer fills. A bigger buffer only delays both problems, and its size has no stated reason. Letting the consumer close the channel turns the producer's next send into a panic, and a shared slice gives up streaming altogether.
- q: >-
    Which buffer size passes review under the rule "channel size is one or none, anything else needs a reason"?
  options: ["`make(chan Job, 64)` because 64 felt about right in testing", "`make(chan Line, runtime.NumCPU())` for a log reader's output", "`make(chan result, len(urls))` for one send per URL goroutine", "`make(chan Event, 10000)` so the producer is never slowed"]
  answer: 2
  explanation: >-
    A buffer with exactly one slot per sender is a proof that no send can block, which is the kind of reason the rule asks for: each URL goroutine sends once and can always exit. A large buffer hides a slow consumer until it fills, a size that felt right has no stated basis, and the CPU count has nothing to do with how far a reader may get ahead of its consumer.
```
