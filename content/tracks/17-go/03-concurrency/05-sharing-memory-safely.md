---
slug: sharing-memory-safely
title: "Sharing memory safely: when a mutex beats a channel"
description: What the Go wiki actually says about mutexes and channels, the mutex idioms reviewers expect, RWMutex and sync.Map measured at 1, 4 and 16 goroutines, what atomics can and cannot make safe, sync.Once and OnceValue, why copying a lock is a bug, why concurrent map writes kill the process, why benign races are not, and what the race detector finds.
minutes: 55
difficulty: hard
tags: [go, golang, mutex, rwmutex, atomic, sync-once, copylocks, data-race, race-detector, memory-model, concurrency]
---
A Python service counts events by name. The counter is a dictionary and a lock, because several threads update it:

```python
class Counts:
    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._counts: dict[str, int] = defaultdict(int)

    def inc(self, name: str) -> None:
        with self._lock:
            self._counts[name] += 1
```

The engineer porting it has just read the Go proverb "Don't communicate by sharing memory, share memory by communicating", and concludes that a lock is not the Go way. So the map gets an owner goroutine, and every access becomes a message:

```go
// ActorCounts is the habit: a goroutine owns the map, and every access is a
// message to it.
type ActorCounts struct {
	incs chan string
	gets chan getRequest
	done chan struct{}
}

type getRequest struct {
	name  string
	reply chan int
}

func NewActorCounts() *ActorCounts {
	c := &ActorCounts{
		incs: make(chan string),
		gets: make(chan getRequest),
		done: make(chan struct{}),
	}
	go c.loop()
	return c
}

func (c *ActorCounts) loop() {
	counts := make(map[string]int)
	for {
		select {
		case name := <-c.incs:
			counts[name]++
		case r := <-c.gets:
			r.reply <- counts[r.name]
		case <-c.done:
			return
		}
	}
}

func (c *ActorCounts) Inc(name string) { c.incs <- name }

func (c *ActorCounts) Get(name string) int {
	r := getRequest{name: name, reply: make(chan int)}
	c.gets <- r
	return <-r.reply
}

func (c *ActorCounts) Close() { close(c.done) }
```

It is correct, and it costs more than it looks. Every `Get` allocates a reply channel and makes two channel round trips through a goroutine that serialises reads as well as writes. The type now owns a goroutine, so it needs a constructor, a `Close`, and callers who remember to call it ([goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes) is about exactly that), and a `Get` after `Close` blocks forever. Measured on this track's machine (Go 1.27.1, a 32-thread Ryzen 9 9950X3D under WSL2, `GOMAXPROCS=4`), with nine `Get`s to each `Inc`: **302 to 347 ns per operation** through the owner goroutine, against **13 ns** for the same map behind a mutex from one goroutine and **26 to 28 ns** from four. The review comment: "This is a mutex with extra steps."

This lesson is about choosing the primitive: when a channel really is the better tool, how Go code uses a mutex, when `RWMutex`, `sync.Map` and atomics pay, `sync.Once`, why copying a lock is a bug, and what the race detector can and cannot tell you. It builds on [races, mutexes and invariants](/learn/systems/concurrency/races-mutexes-and-invariants), which covers what a lock protects and what contention costs in any language, and on the shared-memory section of [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials).

## Channels for ownership, mutexes for state

The proverb is real, and Effective Go's section "Share by communicating" explains it: when a value is handed from goroutine to goroutine over a channel, only one goroutine has access to it at a time, so races cannot happen by design. The same section warns that the approach "can be taken too far": reference counts may be best done with a mutex around an integer. The proverb is about data that *moves*. A counter that every request updates in place does not move anywhere.

The Go project's own wiki page "Use a sync.Mutex or a channel?" says so directly. Its answer is "Use whichever is most expressive and/or most simple", it calls over-using channels and goroutines "a common Go newbie mistake", and it ends with a two-column guide:

| Channel | Mutex |
|---|---|
| Passing ownership of data | Caches |
| Distributing units of work | State |
| Communicating async results | |

The rule of thumb that follows: **channels for transferring ownership and coordinating; mutexes for protecting state.** A request body handed from a reader to a parser to a writer is ownership moving: a pipeline (the [channels lesson](/learn/go/concurrency/channels-and-select)). "Stop now" is coordination: a closed channel or a cancelled context. A map that many goroutines read and update is state: a mutex. The test in review is whether the data has an owner that changes over time. If the honest answer is "everyone, all the time", a goroutine serving requests for it is a lock implemented with a scheduler.

Channels win when the state machine is easier to read as a loop than as locking rules: a connection with a read deadline, a retry timer and a shutdown signal is a `select` over four channels, and that is clearer than four flags under a lock. The wiki's own escape hatch says the same in the other direction: if your locking rules are getting too complex, ask whether channels would be simpler.

## The mutex idioms

Here is the same counter as a Go reviewer expects it:

```go
// Counts counts events by name. The zero value is ready to use, and a Counts
// is safe for concurrent use.
type Counts struct {
	mu     sync.Mutex
	counts map[string]int // guarded by mu
}

func (c *Counts) Inc(name string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.counts == nil {
		c.counts = make(map[string]int)
	}
	c.counts[name]++
}

func (c *Counts) Get(name string) int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.counts[name]
}
```

Each line carries a convention, and each convention has a reason:

- **The mutex sits directly above the fields it guards, with a comment saying so.** Go has no way to attach a lock to data in the type system, unlike Rust's `Mutex<T>`, whose guard is the only way to reach the data. The comment and the position are the whole contract. Fields declared above the mutex are by convention not guarded by it (immutable after construction, such as a clock or a config).
- **`defer mu.Unlock()` straight after `Lock`.** It releases the lock on every return path, including a panic, so a handler that panics cannot leave the lock held for every later request. The Go 1.14 release notes say most uses of `defer` now cost almost nothing over calling the function directly; measured, an uncontended lock, map increment and unlock took 18.5 to 19.4 ns with the unlock deferred or called directly, a difference lost in the noise.
- **Pointer receivers, unexported mutex, no embedding.** A method with a value receiver locks a copy (below). An exported or embedded `sync.Mutex` makes `Lock` and `Unlock` part of your API: Uber's style guide (one company's conventions) shows `type SMap struct { sync.Mutex; … }` as the bad example because the `Mutex` field and its methods become "unintentionally part of the exported API".
- **A usable zero value.** The zero `sync.Mutex` is unlocked and ready, so `var c Counts` works, and the map is made on first use. Uber's guide also says there is almost never a reason for a pointer to a mutex.
- **The doc comment says it is safe for concurrent use.** Google's style guide, best practices, "Concurrency" under documentation conventions: read-only operations are assumed safe and mutating ones are not, so a type that is safe for concurrent mutation should say so.

### When not to defer: never call out while holding a lock

The one place `defer` is wrong is when the function does something slow or foreign after it has finished with the data. A lock held across a network call makes every other request wait for it; a lock held while calling a callback hands your lock to code you do not control. Go's `sync.Mutex` is not reentrant, and unlike Python, which has `threading.RLock`, Go has no reentrant variant, so a callback that calls back into the same type deadlocks:

```go
// Publish calls every subscriber. It copies the list under the lock and
// calls the subscribers after releasing it: a subscriber may be slow, and
// may call back into the Broker.
func (b *Broker) Publish(e Event) {
	b.mu.Lock()
	subs := slices.Clone(b.subs)
	b.mu.Unlock()
	for _, f := range subs {
		f(e)
	}
}

// PublishHoldingLock is the habit: the deferred Unlock runs after every
// subscriber has returned.
func (b *Broker) PublishHoldingLock(e Event) {
	b.mu.Lock()
	defer b.mu.Unlock()
	for _, f := range b.subs {
		f(e)
	}
}
```

With a subscriber that subscribes a welcome-email handler on a user's first login, `Publish` works and `PublishHoldingLock` stops the program:

```text
fatal error: all goroutines are asleep - deadlock!

goroutine 1 [sync.Mutex.Lock]:
…
main.(*Broker).Subscribe(…)
	/…/notify.go:20 +0x4d
main.main.func1(…)
	/…/notify.go:51 +0x46
main.(*Broker).PublishHoldingLock(…)
	/…/notify.go:43 +0xab
```

In a server it does not stop: that request hangs, and so does every later one that needs the lock. The shape that avoids it is the one `Publish` uses: lock, copy or compute what you need, unlock, then do the slow or foreign work. Keep critical sections to reads and writes of the guarded fields.

## RWMutex: when it actually helps

`sync.RWMutex` lets any number of readers hold the lock at once, or one writer. It sounds like a free win for read-heavy data, and it is often not. To find out, a program shared a 1,000-key map between 1, 4 and 16 goroutines (with `GOMAXPROCS` set to match) behind a `Mutex`, an `RWMutex` and a `sync.Map`. The figures are time per operation across all goroutines, so lower is more throughput; each is a median of three measurements, and the ranges span two runs of the program:

| Workload | Goroutines | `Mutex` | `RWMutex` | `sync.Map` |
|---|---|---|---|---|
| Single-key reads only | 1 | 12 to 17 ns | 12 to 15 ns | 14 to 20 ns |
| | 4 | 27 ns | 17 to 29 ns | 3 to 5 ns |
| | 16 | 31 to 36 ns | 23 to 26 ns | 1 ns |
| One write in ten | 1 | 12 to 13 ns | 13 to 14 ns | 18 to 24 ns |
| | 4 | 25 to 26 ns | 15 to 23 ns | 7 to 18 ns |
| | 16 | 32 to 37 ns | 15 to 24 ns | 7 to 52 ns |
| Reads that scan 64 entries under the lock | 1 | 311 to 714 ns | 317 to 683 ns | |
| | 4 | 332 to 696 ns | 98 to 106 ns | |
| | 16 | 340 to 518 ns | 36 to 76 ns | |

Three findings, each with its mechanism:

1. **For short critical sections, `RWMutex` barely helps, and neither lock scales.** With single-key reads, adding goroutines made *both* locks slower in total, not faster: more cores did less work. An `RLock` is an atomic add on a reader count that every reader shares, so every read still moves one cache line between cores; when the critical section is a few nanoseconds, that cache-line traffic is the cost, and it is the same traffic a `Mutex` has. On this machine `RWMutex` ranged from slightly slower than `Mutex` to modestly faster; on few cores and short reads it often loses outright, because it does more bookkeeping per operation.
2. **`RWMutex` pays when readers hold the lock long enough to overlap.** A read that scans 64 entries under the lock took 5 to 10 times less time per operation with `RWMutex` at 16 goroutines, because readers really ran in parallel. The question is not "is it read-heavy?" but "is each read long compared with the cost of the lock?"
3. **`sync.Map` is the only one whose reads scale**, about 1 ns per operation at 16 goroutines, because its reads take no lock at all. Its writes are slower and much noisier (7 to 52 ns), and it is untyped (`any` in, type assertion out). Its documentation says most code should use a plain map with a lock instead, and names its two good cases: an entry written once and read many times, as in caches that only grow, and goroutines working on disjoint sets of keys. Go 1.24 replaced its implementation with a concurrent hash trie, which improved writes; older benchmarks you find predate that.

Two rules from the `RWMutex` documentation shape how it fails. **Writers are preferred:** once a goroutine is waiting in `Lock`, new `RLock` calls block until that writer has had its turn, so readers cannot starve a writer. The consequence is the second rule: **read locks cannot be taken recursively.** A goroutine that holds a read lock and calls a function that takes it again deadlocks as soon as a writer arrives between the two calls, a bug that passes every test without a concurrent writer. (`sync.Mutex` has its own fairness mechanism: a waiter that has waited more than 1 ms switches the mutex into a starvation mode that hands the lock directly to the oldest waiter, which bounds tail latency under contention.)

The position this course takes: start with `Mutex`. Switch to `RWMutex` when a profile shows readers waiting on each other *and* the read critical section is long (a scan, a copy, a serialisation), and keep the measurement in the commit message. Use `sync.Map` for its two documented cases, or a grow-only cache read on every request across many cores. For anything else, shard the map (one lock per shard) before reaching for either.

## Atomics: one word at a time

`sync/atomic` performs single-word operations (load, store, add, swap, compare-and-swap) that no other goroutine can see half-done, and that establish happens-before like a lock does. Go 1.19 added typed atomics, `atomic.Int64`, `atomic.Bool`, `atomic.Pointer[T]` and friends, which are what new code uses: the older functions (`atomic.AddInt64(&x, 1)`) work on a plain `int64` that the rest of the code can still read non-atomically by mistake, and the typed versions make that impossible. Uber's guide recommended its own `go.uber.org/atomic` package for the same reason before the standard library had them.

What an atomic makes safe is exactly one word: a counter, a flag, a pointer. Go essentials measured the payoff: with 8 goroutines incrementing a counter, 5.4 ns per increment with `atomic.Int64` against 32 ns with a `Mutex`. The most useful atomic in application code is `atomic.Pointer[T]` holding an immutable snapshot: readers load a pointer and never lock, a writer builds a new value and swaps it in.

```go
type Server struct {
	cfg atomic.Pointer[Config] // set by New; replaced whole, never modified
}

func New(c *Config) *Server {
	s := &Server{}
	s.cfg.Store(c)
	return s
}

// Limit is called on every request.
func (s *Server) Limit(route string) int {
	return s.cfg.Load().Limits[route]
}

// SetLimit publishes a new version with one limit changed: copy, change,
// swap. Writing into the current Config's map instead would race with every
// reader, atomic pointer or not. CompareAndSwap retries if another update
// was published in between.
func (s *Server) SetLimit(route string, n int) {
	for {
		old := s.cfg.Load()
		next := &Config{Version: old.Version + 1, Limits: maps.Clone(old.Limits)}
		next.Limits[route] = n
		if s.cfg.CompareAndSwap(old, next) {
			return
		}
	}
}
```

What an atomic cannot make safe is two words that must agree. Here is the habit that breaks on that, a request count and the time of the latest request, each atomic on its own:

```go
// AtomicStats is the habit: each field is safe on its own.
type AtomicStats struct {
	count atomic.Int64
	last  atomic.Int64 // the time of the latest request
}

func (s *AtomicStats) Record() {
	n := s.count.Add(1)
	s.last.Store(n) // another Record may have run between these two lines
}

func (s *AtomicStats) Snapshot() (count, last int64) {
	return s.count.Load(), s.last.Load()
}
```

With time as a logical clock (record *n* happens at time *n*, so a consistent snapshot has `last == count`), four goroutines recording a million times each and one taking snapshots as fast as it could:

```text
two atomics: 739934 of 4115404 snapshots inconsistent
one mutex:   0 of 1268461 snapshots inconsistent
```

Between 14% and 24% of snapshots across three runs showed a count from one moment and a time from another. Each field was race-free; the *pair* was not, because an invariant that spans two fields can only be kept by something that covers both. There are two windows, and the race detector would report neither, because there is no data race: a reader can run between `Add` and `Store`, and two writers can reach `Store` in the opposite order from their `Add`s, moving `last` backwards. The fix is one mutex over both fields. The first exercise is this bug.

## `sync.Once`, `OnceFunc` and `OnceValue`

Lazy initialisation is the classic place where a "harmless" race hides:

```go
// The habit: a nil check. Two goroutines can both see nil and both build,
// and a reader can see the pointer without seeing what it points to.
var badRules *regexp.Regexp

func rulesHabit() *regexp.Regexp {
	if badRules == nil { // a data race on first use
		badRules = regexp.MustCompile(`^/(admin|internal)/`)
	}
	return badRules
}
```

The second failure in that comment is not hypothetical: the memory model's section "Incorrect synchronization" shows this pattern and says there is no guarantee that observing the pointer implies observing the writes that built what it points to. `sync.Once` runs a function exactly once, makes concurrent callers wait until it has finished, and makes its effects visible to all of them. Go 1.21 added three wrappers that cover the common shapes without a separate variable:

```go
// sync.OnceValue (Go 1.21) runs the function on the first call, makes every
// concurrent caller wait for it, and returns the same value afterwards.
var adminPaths = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`^/(admin|internal)/`)
})

// sync.OnceValues does the same for a value and an error. The error is
// remembered too: a failure on first use is the answer forever.
var blocklist = sync.OnceValues(func() (map[string]bool, error) {
	raw := "203.0.113.7,198.51.100.23"
	if raw == "" {
		return nil, errors.New("blocklist: empty")
	}
	m := map[string]bool{}
	for _, ip := range strings.Split(raw, ",") {
		m[ip] = true
	}
	return m, nil
})
```

`OnceFunc` is the same for a function with no result. Two edges: the result, including an error, is cached for the life of the value, so a transient failure at first use (a network blip while loading a blocklist) becomes permanent; and if the function panics, the documentation says every later call panics with the same value. Use them for things that cannot fail transiently (compiling a constant regexp, parsing embedded data), and use an explicit retry or a constructor that returns an error for things that can.

## Copying a lock is a bug

A `sync.Mutex` is a struct holding the lock's state. Copy it and you have two locks; the copy is in whatever state the original was in at the moment of copying. Every way Go copies a value copies a mutex inside it: a value receiver, a range variable, a function argument, an assignment.

```go
// Snapshot has a value receiver: it locks a copy, made without the lock held.
func (s Stats) Snapshot() int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.hits
}

func report(s Stats) { fmt.Println("hits:", s.Snapshot()) }

func main() {
	shards := make([]Stats, 4)
	for i := range shards {
		shards[i].Hit()
	}
	total := 0
	for _, s := range shards { // s is a copy of each shard, mutex included
		total += s.Snapshot()
	}
	fmt.Println("total:", total)
	report(shards[0])
}
```

It compiles, and it prints the right totals. `go vet`'s `copylocks` analyser, part of the default `go vet` run and therefore of `go test`, reports every copy:

```text
$ go vet .
copylock.go:24:9: Snapshot passes lock by value: copylock.Stats contains sync.Mutex
copylock.go:30:15: report passes lock by value: copylock.Stats contains sync.Mutex
copylock.go:38:9: range var s copies lock: copylock.Stats contains sync.Mutex
copylock.go:42:9: call of report copies lock value: copylock.Stats contains sync.Mutex
```

Why it is a bug and not a style point: the copy is made *without* holding the lock, so copying the struct is itself a racy read of every field; the lock you then take protects nothing, because no other goroutine uses that copy; and if the original was locked at the moment of copying, the copy is locked forever. Calling the value-receiver `Snapshot` while another goroutine is inside a pointer-receiver method shows the last case:

```text
fatal error: all goroutines are asleep - deadlock!

goroutine 1 [sync.Mutex.Lock]:
…
main.Stats.Snapshot({{{}, {0x1, 0x0}}, 0x0})
```

The `0x1` in the copied argument is the mutex's state word: locked. Go Code Review Comments, "Receiver Type", states the rule: if the receiver is a struct that contains a `sync.Mutex` or similar synchronising field, the receiver must be a pointer to avoid copying. Google's style decisions, "Copying", generalises it: do not copy a value of type `T` if its methods are associated with `*T`, and that applies to `sync.Mutex`. In practice: every method of a type with a mutex has a pointer receiver, constructors return `*T`, and loops over a slice of such structs index (`s := &shards[i]`) rather than copy.

The analyser recognises any type with `Lock` and `Unlock` methods on its pointer, which is how a type that holds no lock can still opt in. The `sync` package does this itself: `WaitGroup`, `Cond` and `Pool` each contain an unexported `noCopy` field. You can copy the trick:

```go
// noCopy may be embedded in a struct that must not be copied after first
// use. It has no effect at run time; go vet's copylocks check recognises the
// Lock and Unlock methods.
type noCopy struct{}

func (*noCopy) Lock()   {}
func (*noCopy) Unlock() {}

// Ring is a fixed-size buffer that its owner fills in place.
type Ring struct {
	_    noCopy
	buf  []int
	next int
}
```

```text
$ go vet .
nocopy.go:29:11: assignment copies lock value to saved: nocopy.Ring contains nocopy.noCopy
```

## Maps: a fatal error, not a panic

A Go map is not safe for concurrent use when any goroutine writes. The runtime checks, cheaply: a map has a "writing" flag that a write sets for its duration, and an access that finds it set stops the process. It is a fatal error, not a panic, so `recover` cannot catch it and deferred functions do not run:

```go
func main() {
	hits := map[string]int{}
	var wg sync.WaitGroup
	for w := range 2 {
		wg.Go(func() {
			defer func() {
				if r := recover(); r != nil { // never runs: this is not a panic
					fmt.Println("recovered:", r)
				}
			}()
			for i := range 1_000_000 {
				hits[strconv.Itoa(w*i%100)]++
			}
		})
	}
	wg.Wait()
	fmt.Println(len(hits))
}
```

```text
fatal error: concurrent map writes

goroutine 20 [running]:
internal/runtime/maps.fatal(…)
	/…/runtime/panic.go:1195 +0x18
main.main.func1()
	/…/map_crash.go:23 +0x9c
```

The runtime chose to crash because a map written concurrently can corrupt its internal structure, and continuing with a corrupted map would produce wrong answers silently. The check is best-effort: it fires only when two accesses actually overlap, so the absence of the crash in tests proves nothing, and the second exercise's starter shows a map that crashes this way on a laptop and passes on one processor.

## What a data race is, and why "benign" races are not

The memory model's definition: a data race is a write to a memory location happening concurrently with another read or write to that same location, unless all the accesses involved are atomic. Its advice section is two lines: programs that modify data being simultaneously accessed by multiple goroutines must serialise such access; and "Don't be clever."

The clever version is the "benign" race: a flag, a pointer or a counter written by one goroutine and read by another without synchronisation, on the theory that a word-sized write is atomic on the hardware, so the worst case is a slightly stale value. Here is a configuration published that way, next to the same thing with `atomic.Pointer`:

```go
// publishPlain keeps switching the plain pointer between two versions.
func publishPlain() {
	for i := 0; ; i++ {
		if i%2 == 0 {
			plain = v1
		} else {
			plain = v2
		}
	}
}
```

A reader counted which version it saw in 100 million reads, while the publisher ran on another core:

```text
plain pointer:   map[1:100000000]
atomic.Pointer:  map[1:50100156 2:49899844]
```

The reader never saw version 2, not even once. The hardware did not lose anything; the compiler removed the writes. `go build -gcflags=-S` shows what `publishPlain` became:

```text
main.publishPlain STEXT nosplit size=3 align=0x0 args=0x0 locals=0x0 funcid=0x0
	0x0000 00000 (vanishing.go:22)	TEXT	main.publishPlain(SB), NOSPLIT|NOFRAME|ABIInternal, $0-0
	0x0000 00000 (vanishing.go:23)	XCHGL	AX, AX
	0x0001 00001 (vanishing.go:1)	JMP	0
```

An empty infinite loop. The compiler is allowed to assume the program is race-free, and in a race-free program nobody can observe stores made by a loop that never synchronises with anyone, so it deleted them. The memory model warns about exactly this in its busy-waiting example: there is no guarantee that a write will ever be observed by a goroutine that does not synchronise with the writer. And for values larger than a word (interfaces, slices, strings, maps), it adds that a race can produce a value no goroutine wrote, such as one slice's pointer with another's length, which can lead to arbitrary memory corruption. "Benign" means "has not hurt yet on this compiler and this CPU".

## The race detector

`go test -race`, `go build -race` and `go run -race` build with ThreadSanitizer, a runtime from the LLVM project. The compiler instruments every memory access in Go code; the runtime keeps *shadow memory* recording, for recent accesses to each 8-byte word, which goroutine made them and at what point in that goroutine's logical clock; and every synchronisation operation (a channel send, an `Unlock`, a `Done`, an atomic) merges vector clocks, which is the happens-before relation of the memory model made executable. When an access finds a previous conflicting access in the shadow word that its own clock does not order before it, that is a data race by definition, and it is reported with both stacks.

That design has two consequences you have to plan around. **It costs.** On a small workload (four goroutines counting two million words into a map under a mutex), measured three times: 0.20 to 0.26 s and 5.7 to 6.7 MiB peak memory without `-race`, 2.00 to 2.13 s and 31.7 to 32.2 MiB with it. Roughly 8 to 10 times slower and 5 times the memory, which is why it runs in CI and in a canary at most, not in production. **It only sees what happened.** It reports races between accesses that actually executed, in the order they executed. A test that never runs two goroutines at once proves nothing, and a race between two code paths that happened to be ordered by an unrelated lock in this run is invisible in this run. Run the program in the next section with one worker and the detector says nothing; with two, it reports the bug on its first run.

It also cannot run in this platform's exercises: they execute as WebAssembly on one processor, where ThreadSanitizer does not exist. That is why this lesson shows its output on your behalf, and why the track's capstone, which runs on your machine, makes `go test -race` part of the build.

## `sync.Cond`, in one paragraph

`sync.Cond` is Go's condition variable: a lock, `Wait` that releases it and sleeps, and `Signal` or `Broadcast` to wake waiters. Its documentation says that for many simple use cases, users will be better off using channels: `Broadcast` corresponds to closing a channel and `Signal` to sending on one. The reason is that a `Cond` cannot be combined with anything else: a goroutine in `Wait` cannot also wait for a context to be cancelled or a timer to fire, so every `Cond`-based design eventually needs a second mechanism for shutdown. Use a channel for "something happened" (closed once for a broadcast, buffered with one slot for a "there is new work" nudge), and keep `Cond` for a hot, lock-protected structure where profiling shows the channel version is the bottleneck. Mechanics are in [condition variables and semaphores](/learn/systems/concurrency/condition-variables-and-semaphores).

## When to break the rule

- **An actor when the state machine is the point.** A goroutine that owns a connection, its timers and its retries is clearer as a `select` loop than as locked fields; the opening's mistake was using one for a plain map.
- **A lock across slow work when the work must be exclusive.** Writing a file that two goroutines must never write at once, or a database migration, holds a lock across I/O on purpose; document it, and keep everything else off that lock.
- **Atomics for two fields when one is only a hint.** If the second value is advisory (a debug page's "last seen" time), two atomics are fine; say so in a comment, because the next reader will assume the pair is consistent.

## How it fails in production

**The process exits with `fatal error: concurrent map writes` under load, never in tests.** Symptom: crashes with no panic handler output, clustered at peak traffic. Diagnosis: the stack names the map write; tests ran sequentially or on few goroutines; often a mutex was present but locked a copy (a value receiver). Fix: lock every access through a pointer receiver, run `go vet` and `go test -race` in CI with tests that really run goroutines concurrently.

**p99 latency jumps whenever one dependency slows down, across unrelated endpoints.** Symptom: endpoints that never call the slow dependency slow down with it. Diagnosis: a goroutine profile (the next lesson) shows hundreds of goroutines in `sync.Mutex.Lock` on one lock, whose holder is in a network call. Fix: never hold a lock across I/O or callbacks; copy what you need, unlock, then call.

**A dashboard shows impossible combinations.** Symptom: a request rate with a "last request" time from before the counter moved, or a total that briefly disagrees with its parts. Diagnosis: two atomics for one invariant; the race detector is silent because there is no data race. Fix: one mutex over the fields that must agree, or one `atomic.Pointer` to an immutable struct holding all of them.

**A request hangs forever after a feature flag reload.** Symptom: a handful of requests time out at the load balancer after each reload. Diagnosis: a goroutine holding an `RLock` calls a helper that takes `RLock` again; a writer arriving in between blocks the second `RLock`, and the writer waits for the first. Fix: never take a read lock while holding one; split helpers into locked and unlocked variants (`get` assumes the lock is held, `Get` takes it).

## What a reviewer flags

- **A goroutine and channels guarding a plain map or counter.** Fix: a mutex next to the fields.
- **A mutex without a comment naming what it guards, or guarded fields above it.** Fix: mutex first, guarded fields below, `// guarded by mu`.
- **A value receiver, range variable or by-value parameter on a type with a lock.** `go vet` reports it. Fix: pointer receivers, `&s[i]`, `*T` parameters.
- **An embedded or exported mutex.** Fix: an unexported `mu` field.
- **A callback, channel send or network call under a lock.** Fix: copy under the lock, act after unlocking.
- **`RWMutex` without a measurement.** Fix: `Mutex`, unless readers hold the lock long and contend.
- **Two atomics that must agree.** Fix: one mutex, or one atomic pointer to an immutable struct.
- **`if x == nil { x = build() }` on shared state.** Fix: `sync.OnceValue`.
- **A flag or pointer shared without synchronisation, defended as benign.** Fix: `atomic.Bool` or `atomic.Pointer[T]`.

## Try it locally

The race detector does not run in the exercise sandbox, so try it on your machine. Save this as `racy.go`: a `Stats` type whose `Miss` method forgot the lock, and a `main` that runs as many workers as its argument says.

```go
// Command racy has a data race that happens only when more than one worker
// runs: run it under -race with 1 worker and then with 2.
package main

import (
	"fmt"
	"os"
	"strconv"
	"sync"
)

type Stats struct {
	mu     sync.Mutex
	hits   int // guarded by mu
	misses int // guarded by mu
}

func (s *Stats) Hit() {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.hits++
}

func (s *Stats) Miss() {
	s.misses++ // forgot the lock
}

func main() {
	workers, _ := strconv.Atoi(os.Args[1])
	s := &Stats{}
	var wg sync.WaitGroup
	for w := range workers {
		wg.Go(func() {
			for i := range 100_000 {
				if (i+w)%10 == 0 {
					s.Miss()
				} else {
					s.Hit()
				}
			}
		})
	}
	wg.Wait()
	fmt.Println("hits", s.hits, "misses", s.misses)
}
```

Then run it with one worker and with two:

```text
$ go run -race racy.go 1
hits 90000 misses 10000
$ go run -race racy.go 2
==================
WARNING: DATA RACE
Read at 0x00c00012e010 by goroutine 8:
  main.(*Stats).Miss()
      racy.go:25 +0x92
  main.main.func1()
      racy.go:36 +0xc0

Previous write at 0x00c00012e010 by goroutine 9:
  main.(*Stats).Miss()
      racy.go:25 +0xaa
  main.main.func1()
      racy.go:36 +0xc0
…
==================
hits 180000 misses 20000
Found 2 data race(s)
exit status 66
```

Read it from the top: the two accesses (a read and a previous write to the same address), the line of each (`racy.go:25`, the unlocked `s.misses++`), and the goroutines that made them. Notice three things. With one worker there is no report, because there is no second goroutine to race with: the detector checks executions, not code. The counts are correct in this run, and the race is still a bug: correctness by luck. And the exit status is 66, so `go test -race` fails the build even when every assertion passed. The other transcripts in this lesson come from tools you already have: `go vet` on any package that copies a lock prints the `copylocks` reports, and `go build -gcflags=-S` on a file with a racy publishing loop shows the compiler's version of it.

## Exercises

The first exercise runs on one processor, where goroutines interleave only where they block or yield; its tests use a clock that takes a snapshot in the middle of your update, which is the moment another core would see. The second is about the bug `go vet` finds and the sandbox cannot: its starter passes every test here and crashes on a laptop.

```exercise
id: consistent-stats
title: "Fix it: a count and a timestamp that disagree"
prompt: |
  `Stats` counts requests and remembers when the latest one happened, and
  a dashboard shows both from one `Snapshot`. Each field is an atomic, so
  there is no data race and the race detector would say nothing, yet a
  snapshot can show a count from one moment and a time from another.

  Fix it so that every `Snapshot` is one consistent moment: `LastAt` is
  the time of the latest request counted in `Requests`. The two fields
  change together, so keep them under one `sync.Mutex`; this exercise
  forbids `sync/atomic` in your file. Two more requirements come with the
  lock:

  - the clock is the caller's code, and the tests' clock calls back into
    `Stats` to take a snapshot, so do not call it while holding the lock;
  - because the clock is read before the lock is taken, requests can
    reach the lock in a different order from their times: `LastAt` must
    be the latest time recorded, never an earlier one that arrived last.

  Done when the tests pass and the checks are quiet.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"sync/atomic"
    	"time"
    )

    // A Snapshot is the count of requests and the time of the latest one, as
    // they were at one moment. LastAt is zero when Requests is 0.
    type Snapshot struct {
    	Requests int64
    	LastAt   time.Time
    }

    // Stats counts requests and remembers when the latest one happened. It is
    // safe for concurrent use.
    type Stats struct {
    	clock    func() time.Time
    	requests atomic.Int64
    	lastAt   atomic.Int64 // UnixNano of the latest request
    }

    // NewStats returns empty Stats that read the time from clock.
    func NewStats(clock func() time.Time) *Stats {
    	return &Stats{clock: clock}
    }

    // Record counts one request, at the time the clock gives.
    func (s *Stats) Record() {
    	s.requests.Add(1)
    	s.lastAt.Store(s.clock().UnixNano())
    }

    // Snapshot returns the count and the time of the latest request together.
    func (s *Stats) Snapshot() Snapshot {
    	n := s.requests.Load()
    	if n == 0 {
    		return Snapshot{}
    	}
    	return Snapshot{Requests: n, LastAt: time.Unix(0, s.lastAt.Load())}
    }
test_file:
  go: |
    package exercise

    import (
    	"runtime"
    	"sync"
    	"testing"
    	"time"
    )

    var start = time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)

    // at returns the time of the n-th request in these tests: n seconds after start.
    func at(n int64) time.Time {
    	if n == 0 {
    		return time.Time{}
    	}
    	return start.Add(time.Duration(n) * time.Second)
    }

    func TestNewStatsAreEmpty(t *testing.T) {
    	s := NewStats(func() time.Time { return start })
    	if got := s.Snapshot(); got.Requests != 0 || !got.LastAt.IsZero() {
    		t.Errorf("Snapshot() = %+v; want zero requests and a zero LastAt", got)
    	}
    }

    func TestCountsRequestsAndKeepsTheLatestTime(t *testing.T) {
    	var n int64
    	s := NewStats(func() time.Time { n++; return at(n) })
    	for range 3 {
    		s.Record()
    	}
    	if got := s.Snapshot(); got.Requests != 3 || !got.LastAt.Equal(at(3)) {
    		t.Errorf("Snapshot() = {%d, %v}; want {3, %v}", got.Requests, got.LastAt, at(3))
    	}
    }

    // The clock below takes a snapshot every time Record asks it for the time.
    // That is the moment another goroutine could take one on a real machine: in
    // the middle of a Record. Each snapshot must still be one consistent moment.
    func TestASnapshotTakenDuringRecordIsConsistent(t *testing.T) {
    	var s *Stats
    	var n int64
    	s = NewStats(func() time.Time {
    		got := s.Snapshot()
    		if !got.LastAt.Equal(at(got.Requests)) {
    			t.Errorf("snapshot taken during request %d = {%d, %v}; want a count and the time of that count's request, {%d, %v}",
    				n+1, got.Requests, got.LastAt, got.Requests, at(got.Requests))
    		}
    		n++
    		return at(n)
    	})
    	for range 3 {
    		s.Record()
    	}
    }

    func TestCountsEveryConcurrentRequest(t *testing.T) {
    	var mu sync.Mutex
    	var n int64
    	s := NewStats(func() time.Time {
    		mu.Lock()
    		n++
    		now := at(n)
    		mu.Unlock()
    		return now
    	})
    	var wg sync.WaitGroup
    	for range 50 {
    		wg.Go(func() {
    			for range 100 {
    				s.Record()
    			}
    		})
    	}
    	wg.Wait()
    	if got := s.Snapshot(); got.Requests != 5000 || !got.LastAt.Equal(at(5000)) {
    		t.Errorf("Snapshot() after 50 goroutines x 100 requests = {%d, %v}; want {5000, %v}", got.Requests, got.LastAt, at(5000))
    	}
    }

    // Here some clock readings let other goroutines run before they return, so
    // requests reach Stats in a different order from their times.
    func TestLastAtNeverGoesBackwards(t *testing.T) {
    	var mu sync.Mutex
    	var n int64
    	s := NewStats(func() time.Time {
    		mu.Lock()
    		n++
    		now, slow := at(n), n%3
    		mu.Unlock()
    		for range slow { // a slow clock reading, sometimes
    			runtime.Gosched()
    		}
    		return now
    	})
    	var wg sync.WaitGroup
    	for range 10 {
    		wg.Go(func() {
    			for range 10 {
    				s.Record()
    			}
    		})
    	}
    	wg.Wait()
    	if got := s.Snapshot(); got.Requests != 100 || !got.LastAt.Equal(at(100)) {
    		t.Errorf("Snapshot() = {%d, %v}; want {100, %v}: LastAt is the latest request's time, whatever order the requests arrived in", got.Requests, got.LastAt, at(100))
    	}
    }
forbid:
  - pattern: '"sync/atomic"'
    message: "Two atomics cannot keep two fields consistent: a reader can run between the two updates. Guard both fields with one mutex."
hints:
  - "A reader can run between any two atomic operations. Which single thing can cover the update of both fields?"
  - "Read the clock into a local variable first, then lock, update both fields, and unlock."
  - "Keep the later of the stored time and the new one: `if now.After(s.lastAt) { … }`."
```

```exercise
id: sharded-counter
title: "Make it idiomatic: stop copying the locks"
prompt: |
  `Counter` spreads its counts over eight shards, each with its own
  mutex, so that goroutines counting different names rarely wait for each
  other. Every test passes here, on one processor. On a laptop,
  `TestCountsFromManyGoroutines` crashes with `fatal error: concurrent map
  writes`, because three places copy a shard's mutex and then lock the
  copy, which protects nothing.

  `go vet`'s `copylocks` check reports all three. Make it quiet the way a
  reviewer expects: methods on a type that contains a mutex take pointer
  receivers, and a loop over structs that contain one works on each
  element in place rather than on a copy. Keep `sync.Mutex` as a value
  field: this exercise forbids a pointer to a mutex, which would silence
  the check by sharing one lock between copies instead of not copying.

  Done when the tests still pass and `go vet` is quiet.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"hash/maphash"
    	"sync"
    )

    const shardCount = 8

    type shard struct {
    	mu     sync.Mutex
    	counts map[string]int
    }

    // Counter counts events by name. Names are spread over several shards, each
    // with its own lock, so goroutines counting different names rarely wait for
    // each other. It is safe for concurrent use.
    type Counter struct {
    	seed   maphash.Seed
    	shards [shardCount]shard
    }

    // NewCounter returns an empty Counter.
    func NewCounter() *Counter {
    	c := &Counter{seed: maphash.MakeSeed()}
    	for i := range c.shards {
    		c.shards[i].counts = make(map[string]int)
    	}
    	return c
    }

    func (c Counter) shardFor(name string) *shard {
    	return &c.shards[maphash.String(c.seed, name)%shardCount]
    }

    // Inc counts one event called name.
    func (c *Counter) Inc(name string) {
    	s := c.shardFor(name)
    	s.mu.Lock()
    	defer s.mu.Unlock()
    	s.counts[name]++
    }

    // Get returns how many events called name have been counted.
    func (c Counter) Get(name string) int {
    	s := c.shardFor(name)
    	s.mu.Lock()
    	defer s.mu.Unlock()
    	return s.counts[name]
    }

    // Total returns how many events have been counted, across all names.
    func (c *Counter) Total() int {
    	total := 0
    	for _, s := range c.shards {
    		s.mu.Lock()
    		for _, n := range s.counts {
    			total += n
    		}
    		s.mu.Unlock()
    	}
    	return total
    }
test_file:
  go: |
    package exercise

    import (
    	"fmt"
    	"sync"
    	"testing"
    )

    func TestCountsEachNameSeparately(t *testing.T) {
    	c := NewCounter()
    	for range 3 {
    		c.Inc("login")
    	}
    	c.Inc("logout")
    	for name, want := range map[string]int{"login": 3, "logout": 1, "search": 0} {
    		if got := c.Get(name); got != want {
    			t.Errorf("Get(%q) = %d, want %d", name, got, want)
    		}
    	}
    }

    func TestTotalCountsEveryName(t *testing.T) {
    	c := NewCounter()
    	for i := range 100 {
    		c.Inc(fmt.Sprintf("event-%d", i%37))
    	}
    	if got := c.Total(); got != 100 {
    		t.Errorf("Total() = %d, want 100", got)
    	}
    }

    func TestANewCounterIsEmpty(t *testing.T) {
    	c := NewCounter()
    	if got := c.Total(); got != 0 {
    		t.Errorf("Total() of a new Counter = %d, want 0", got)
    	}
    	if got := c.Get("login"); got != 0 {
    		t.Errorf("Get(%q) of a new Counter = %d, want 0", "login", got)
    	}
    }

    func TestCountsFromManyGoroutines(t *testing.T) {
    	c := NewCounter()
    	var wg sync.WaitGroup
    	for g := range 20 {
    		wg.Go(func() {
    			for i := range 500 {
    				c.Inc(fmt.Sprintf("event-%d", (g+i)%10))
    			}
    		})
    	}
    	wg.Wait()
    	if got := c.Total(); got != 10_000 {
    		t.Errorf("Total() after 20 goroutines x 500 = %d, want 10000", got)
    	}
    	if got := c.Get("event-3"); got != 1000 {
    		t.Errorf("Get(%q) = %d, want 1000", "event-3", got)
    	}
    }
forbid:
  - pattern: '\*\s*sync\.(RW)?Mutex'
    message: "A pointer to a mutex hides the copies from go vet instead of removing them. Keep the mutex a value field and stop copying the struct that holds it."
hints:
  - "Read each `go vet` line: it names the function and the line where the copy happens."
  - "A value receiver copies the whole Counter, all eight shards included. `shardFor` then returns a pointer into that copy."
  - "`for _, s := range c.shards` copies each shard. Range over the indices and take `&c.shards[i]`."
```

## Senior signals

- You choose by what the data does: channels when ownership moves or goroutines coordinate, a mutex when many goroutines touch state in place, and you can quote the Go wiki's table to a reviewer who says "channels are more idiomatic".
- You write the mutex idioms without thinking (lock next to its fields with a comment, deferred unlock, pointer receivers, unexported, usable zero value) and you never call out while holding a lock.
- You reach for `RWMutex` only with a measurement, know that it helps when reads are long rather than merely frequent, and know `sync.Map`'s two documented use cases.
- You use typed atomics for single words and `atomic.Pointer` for immutable snapshots, and you know that two atomics cannot keep two fields consistent.
- You use `sync.OnceValue` for lazy initialisation and know it caches errors and panics.
- You treat a copied lock as a bug, read `copylocks` output, and know the `noCopy` trick.
- You can define a data race from the memory model, explain why the compiler may delete a "benign" racy write, and say what the race detector costs and why a clean run proves only that this run was clean.

## Check yourself

```quiz
- q: |-
    `SlowHit` locks `s.mu` and holds it for 10 ms. What does this program do?

    ```go
    func (s Stats) Snapshot() int {
    	s.mu.Lock() // locks the copy, which was copied while locked
    	defer s.mu.Unlock()
    	return s.hits
    }

    func main() {
    	s := &Stats{}
    	go s.SlowHit()
    	time.Sleep(time.Millisecond) // SlowHit now holds the lock
    	fmt.Println(s.Snapshot())
    }
    ```
  options: ["Prints 1, after waiting for `SlowHit` to release the lock", "Prints 0, because the copy has an unlocked mutex", "Stops with `fatal error: all goroutines are asleep - deadlock!`", "Fails to compile, since a `Stats` holding a mutex cannot be copied"]
  answer: 2
  explanation: >-
    The value receiver copies Stats, mutex included, while SlowHit holds the lock, so the copy is locked and nobody will ever unlock it; once SlowHit returns, every goroutine is blocked. Copying a mutex compiles; go vet's copylocks check reports it. The fix is a pointer receiver, which locks the real mutex and waits the 10 ms.
- q: |-
    Two goroutines run this loop on one map with no lock. What happens?

    ```go
    wg.Go(func() {
    	defer func() {
    		if r := recover(); r != nil { // never runs: this is not a panic
    			fmt.Println("recovered:", r)
    		}
    	}()
    	for i := range 1_000_000 {
    		hits[strconv.Itoa(w*i%100)]++
    	}
    })
    ```
  options: ["Each goroutine recovers a panic and prints `recovered:`", "Some updates are lost, but the program finishes", "The process ends with `fatal error: concurrent map writes`", "It is safe: each map update is atomic"]
  answer: 2
  explanation: >-
    The runtime detects concurrent writes to a map and stops the process with a fatal error, which is not a panic: recover cannot catch it and deferred calls do not run. It does so because a concurrently written map can be internally corrupted. The check is best-effort, so a run that does not crash proves nothing either.
- q: |-
    A reviewer reads this type, which a dashboard uses to show a request count and the time of the latest request. Which change do they ask for?

    ```go
    type AtomicStats struct {
    	count atomic.Int64
    	last  atomic.Int64 // the time of the latest request
    }

    func (s *AtomicStats) Record() {
    	n := s.count.Add(1)
    	s.last.Store(n) // another Record may have run between these two lines
    }
    ```
  options: ["Store `last` before adding to `count`, so the time is never behind", "Put both fields under one mutex, locked in Record and in Snapshot", "Replace `atomic.Int64` with the older `atomic.AddInt64` functions", "Run the tests with `-race`, which will find the inconsistency"]
  answer: 1
  explanation: >-
    Each field is race-free, but the invariant spans both, and only a lock over both keeps a reader from seeing one updated without the other; measured, 14 to 24% of snapshots disagreed. Reordering the stores moves the window rather than closing it, and two writers can still store out of order. There is no data race, so -race reports nothing.
- q: |-
    `publishPlain` runs on its own goroutine while `main` reads the plain pointer `plain` 100 million times and counts the `Version` of each read. On Go 1.27, what does `main` see?

    ```go
    // publishPlain keeps switching the plain pointer between two versions.
    func publishPlain() {
    	for i := 0; ; i++ {
    		if i%2 == 0 {
    			plain = v1
    		} else {
    			plain = v2
    		}
    	}
    }
    ```
  options: ["About half version 1 and half version 2", "Mostly version 1, with version 2 lagging slightly behind", "Only version 1, the value before the goroutine started", "A crash, from reading a half-written pointer"]
  answer: 2
  explanation: >-
    Measured: version 1 in all 100 million reads. The compiler may assume there is no data race, and in a race-free program no one can observe stores from a loop that never synchronises, so it compiled publishPlain to an empty loop. A word-sized pointer does not tear on this hardware, which is why the race looks benign; with atomic.Pointer the reader saw both versions about equally.
- q: >-
    A map of feature flags is read on every request (one lookup per read) and written once a minute. The service runs with GOMAXPROCS=4 and the flags are behind a sync.Mutex. A reviewer proposes switching to sync.RWMutex for the read-heavy workload. What does the measurement in this lesson suggest?
  options: ["A large win, because readers no longer wait for each other", "Little or no gain, since each read is too short for readers to overlap", "A loss in every case, because RWMutex always costs more than Mutex", "A deadlock risk, because RWMutex cannot be used for maps"]
  answer: 1
  explanation: >-
    With single-key reads, each RLock is an atomic update of a shared reader count, the same cache-line traffic a Mutex causes, so RWMutex was at best modestly faster at 4 goroutines (and slower in one run), and neither lock scaled. RWMutex paid off 5 to 10 times at 16 goroutines only when each read scanned 64 entries under the lock. For a grow-rarely, read-always map, sync.Map or an atomic.Pointer to an immutable map is the scalable option.
```
