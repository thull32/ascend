---
slug: memory-and-the-garbage-collector
title: "Memory and the garbage collector: allocation rate, GOGC, GOMEMLIMIT and containers"
description: Why a Go service that fits its container in Python terms gets OOM-killed, what the collector really charges for, escape analysis and allocation fixes measured with -benchmem, GOGC and GOMEMLIMIT under a cgroup limit, reading RSS against the heap, sync.Pool done right, and the leaks a garbage collector cannot fix.
minutes: 55
difficulty: hard
tags: [go, golang, garbage-collection, gogc, gomemlimit, escape-analysis, sync-pool, containers, oom, memory, performance]
---
A Python service keeps a cache in memory and serves requests that build short-lived buffers. It runs in a container with a 64 MiB limit, and the cache is sized to fit: 44 MiB of entries, warmed over two seconds. Python frees each request's buffers the moment the last reference goes, so memory follows the live data and nobody on the team has ever tuned anything:

```python
import time

cache: list[bytes] = []


def handle_request() -> None:
    for _ in range(16):
        buf = bytearray(4096)  # freed when the function returns: its count drops to zero
        buf[0] = 1


for tick in range(300):  # 300 ticks of 10 ms: 3 seconds
    while len(cache) < min(tick, 200) * 44 * 16 // 200:
        cache.append(b"x" * (64 * 1024))  # the cache warms to 44 MiB over 2 s
    for _ in range(50):
        handle_request()
    time.sleep(0.01)
```

Under `systemd-run --user --scope -p MemoryMax=64M -p MemorySwapMax=0`, Python 3.14 finished with a peak RSS of 54 MiB. The Go port is a close transliteration, and it is correct Go:

```go
// handleRequest stands in for a handler: 64 KiB of buffers, garbage as soon
// as the response is written.
func handleRequest(w io.Writer) {
	for range 16 {
		buf := make([]byte, 4<<10)
		buf[0] = 1
		w.Write(buf)
	}
}
```

```go
	for tick := 0; tick < 300; tick++ { // 300 ticks of 10 ms: 3 seconds
		for len(cache) < min(tick, 200)*44*16/200 {
			cache = append(cache, bytes.Repeat([]byte("x"), 64<<10)) // the cache warms to 44 MiB over 2 s
		}
		for range 50 {
			handleRequest(io.Discard)
		}
```

Under the same 64 MiB limit, with a line printed every 250 ms (measured with Go 1.27.5 on a 32-thread Ryzen 9 9950X3D under WSL2, as is every number in this lesson):

```text
GOMEMLIMIT as the runtime sees it: 9223372036854775807 bytes
    1ms live=  0 MiB goal=  4 MiB rss=  6 MiB gcs=0
  276ms live=  7 MiB goal= 14 MiB rss= 16 MiB gcs=23
  545ms live= 12 MiB goal= 25 MiB rss= 26 MiB gcs=33
  811ms live= 17 MiB goal= 35 MiB rss= 37 MiB gcs=39
 1075ms live= 21 MiB goal= 44 MiB rss= 43 MiB gcs=43
 1341ms live= 28 MiB goal= 57 MiB rss= 57 MiB gcs=47
exit status: 137
```

The kernel killed it (137 is 128 + `SIGKILL`) with 28 MiB of live data, well under half the limit, in three runs out of three. Nothing is leaking. The collector waits until the heap has grown to about twice what was live after the last cycle before it starts the next one, the runtime does not know the container has a limit, and the request buffers are not freed when the request ends: they are garbage until a cycle finds them. The review comment on the deployment is short: "What is `GOMEMLIMIT` for this pod?"

[Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) decodes a `gctrace` line, gives the pacer's formula and reads `-gcflags=-m`. This lesson is what you do with those mechanisms in production.

## What the collector charges for

CPython frees an object the moment its reference count reaches zero and runs a cycle collector for the rest ([memory management](/learn/foundations/how-code-runs/memory-management) covers both), so memory tracks live data closely. Go's collector is a tracing mark-sweep that is **concurrent** (it marks while your goroutines run), **non-moving** (an object never changes address, so the heap is not compacted) and **non-generational** (every cycle marks the whole live heap, young and old alike). Those three words decide what it costs.

The Go team's [A Guide to the Go Garbage Collector](https://go.dev/doc/gc-guide), section "Understanding costs", models it in two lines:

- **Memory:** the live heap plus the new heap allocated before the next mark phase.
- **CPU:** a fixed cost per cycle plus a marginal cost proportional to the live heap that cycle finds.

Garbage is free to collect; finding the live objects is what costs, and it costs once per cycle. How often cycles run is set by how fast you allocate relative to how much the heap may grow. Work through the guide's own example: a service allocates 10 MiB/s, keeps 10 MiB live, and the collector scans 100 MiB per CPU-second.

| Cycle every | New heap per cycle | Peak heap | GC CPU per cycle | GC CPU overhead |
|---|---|---|---|---|
| 1 s | 10 MiB | 20 MiB | 0.1 s | 10% |
| 2 s | 20 MiB | 30 MiB | 0.1 s | 5% |

Half the cycles, half the CPU, 50% more memory: that trade is the only one the collector offers. Two consequences guide everything below. Allocation rate, not the amount of garbage, sets how often you pay; so allocating less is the most effective tuning there is. And the live heap sets what each payment costs; so a 4 GiB cache that never changes still costs a full mark of 4 GiB every cycle, because without generations the collector cannot skip old data. Where the concurrent design still shows up in latency (the guide's "Latency" section lists five sources) is for the next lesson.

## Allocate less, where a profile says it matters

Start from a profile, not a hunch. The guide's "Identifying costs" section names the signals in a CPU profile: `runtime.mallocgc` above about 15% cumulative means a lot of allocation, and `runtime.gcAssistAlloc` above about 5% means goroutines are allocating faster than the collector keeps up. Then find where the allocations come from with a heap profile (below), and read the compiler's escape decisions for those lines.

Three escapes that show up in real code, from `go build -gcflags=-m` on this lesson's `escape.go`:

```text
./escape.go:24:30: tenant escapes to heap
./escape.go:24:38: id escapes to heap
./escape.go:38:13: orders escapes to heap
./escape.go:48:13: make([]byte, 0, 16) escapes to heap
```

Line 24 is `fmt.Sprintf("%s/%d", tenant, id)`: `fmt` takes `...any`, so each argument is boxed into an interface. Line 38 is `sort.Slice(orders, …)`, whose first parameter is `any`. Line 48 is a scratch buffer passed to `w.Write` on an `io.Writer`: the compiler cannot see which `Write` runs, so it assumes the callee keeps the slice. The rewrites:

```go
func cacheKeyAppend(tenant string, id int) string {
	buf := make([]byte, 0, 64)
	buf = append(buf, tenant...)
	buf = append(buf, '/')
	buf = strconv.AppendInt(buf, int64(id), 10)
	return string(buf)
}
```

```go
type statusWriter struct {
	w       io.Writer
	scratch [16]byte // lives as long as the writer: allocated once, reused
}

func (s *statusWriter) writeStatus(code int) error {
	_, err := s.w.Write(strconv.AppendInt(s.scratch[:0], int64(code), 10))
	return err
}
```

Counted with `testing.AllocsPerRun`: the `Sprintf` key took 3 allocations and the append version 1 (the string itself; the 64-byte buffer stays on the stack); `sort.Slice` took 3 and `slices.SortFunc` with `cmp.Compare` took 0, because a generic function needs no interface; the interface `Write` took 1 and the reused scratch buffer 0. Note what `-m` does not tell you: an `append` that outgrows its capacity calls the runtime's `growslice`, which allocates on the heap whatever escape analysis said. A loop appending 1,000 values to a nil slice that never left its function made 7 allocations; 8 values made none, because the compiler now backs small slices with stack memory (the Go 1.25 and 1.26 release notes both say it allocates slice backing stores on the stack "in more situations"). Measure; do not reason from rules.

The common fixes, each benchmarked with `-benchmem` before and after (median of five runs of 300 ms; the machine is shared, so treat the nanoseconds as approximate and the allocation counts as exact):

| Change | Before | After |
|---|---|---|
| 1,000 cache keys: `Sprintf` into a nil slice → `AppendInt` into a sized slice | 3,009 allocs, 75 KB, 59 µs | 1,001 allocs, 32 KB, 18 µs |
| Index 1,000 orders: `map[int]*Order{}` → `make(map[int]*Order, n)` | 22 allocs, 74 KB, 41 µs | 6 allocs, 37 KB, 12 µs |
| Join 100 lines of 40 bytes: `s += l + "\n"` → `strings.Builder` with `Grow` | 100 allocs, 221 KB, 36 µs | 1 alloc, 4.9 KB, 1.0 µs |
| Write 100 lines: `w.Write([]byte(l + "\n"))` → `io.WriteString` | 100 allocs, 4.8 KB, 2.2 µs | 0 allocs, 0.6 µs |
| Parse 1,000 items: return `*Item` → return `Item` | 1,001 allocs, 32 KB, 11 µs | 1 alloc, 25 KB, 4.5 µs |
| 1,000 structs: fields as declared → largest first | 41 KB, 4.0 µs | 25 KB, 2.5 µs |

The mechanisms, one per row:

- **Sizing up front.** A slice grows by reallocating and copying (doubling while small), and a map grows by rehashing into a larger table; a size hint does it once.
- **`+=` on strings** copies the whole string every time: 100 appends of 41 bytes copy about 200 KB. `strings.Builder` appends into one buffer and hands it over without a final copy.
- **`[]byte`/`string` round trips.** Converting copies, unless the compiler proves it unnecessary: a map lookup `m[string(b)]`, a comparison `string(b) == "GET"` and a short non-escaping conversion all measured 0 allocations. What costs is converting back and forth in a loop, as in the `Write` row; `io.WriteString` passes the string straight to a writer's `WriteString` method. Pick one representation at the boundary and stay in it.
- **Small structs by value.** A non-inlined `parseItem` returning a pointer makes every item its own heap object, and the slice holds 1,000 pointers for the collector to follow. Returning the 24-byte struct by value copies it into the slice: one allocation, no pointers. Receivers follow the same reasoning; [methods and interfaces](/learn/go/the-go-way/methods-and-interfaces) owns that rule.
- **Field order.** Go lays out fields in the order you write them, with padding to align each one:

```go
type Padded struct {
	Active  bool
	ID      int64
	Deleted bool
	Score   int64
	Flag    bool
}

type Packed struct {
	ID      int64
	Score   int64
	Active  bool
	Deleted bool
	Flag    bool
}
```

`unsafe.Sizeof` gives 40 bytes for `Padded` (each `bool` pads to 8) and 24 for `Packed`. That matters for large slices of small structs and little else. The guide's "Implementation-specific optimizations" section adds the collector's view: pointer-free objects are never scanned, and scanning stops at an object's last pointer, so indices instead of pointers, and pointer fields first, cut mark work when a profile shows marking is the cost.

## `GOGC`: the price of memory in CPU

`GOGC` is how far, in percent, the heap may grow past the live heap before the next cycle (essentials gives the formula). The guide's "GOGC" section states its job: pick a point on the CPU-memory trade, where doubling it doubles heap overhead and roughly halves GC CPU. Set it with the environment variable or `debug.SetGCPercent` at run time; `off` disables collection unless a memory limit applies.

Essentials showed pauses staying flat across settings. Here is what the setting costs: 32 MiB of linked live data, four goroutines allocating 256 MiB of 192-byte requests, `GOMAXPROCS=4`, a 512 MiB cgroup, three runs each. GC CPU is the runtime's `/cpu/classes/gc/total` minus idle-time workers, as a share of GC plus user CPU:

| Setting | GC cycles | GC CPU | Peak RSS |
|---|---|---|---|
| `GOGC=50` | 11–12 | 15–18% | 81–86 MB |
| `GOGC=100` | 5–6 | 8–11% | 114–133 MB |
| `GOGC=200` | 2–3 | 6% | 165–191 MB |
| `GOGC=off` | 0 | 0% | 345 MB |
| `GOGC=off`, `GOMEMLIMIT=100MiB` | 7 | 11–12% | 98–99 MB |

Each doubling of `GOGC` roughly halved cycles and GC CPU and added about one live heap's worth of peak memory, as the model predicts. Wall time moved less than run-to-run noise because four cores absorbed the GC work; on a CPU-bound service that share comes straight out of throughput.

## `GOMEMLIMIT`: a ceiling, and the trap under it

Go 1.19 added a soft limit on the runtime's total memory: `GOMEMLIMIT` (bytes, with an optional suffix such as `MiB`) or `debug.SetMemoryLimit`. The guide's "Memory limit" section defines what it counts, `Sys - HeapReleased`: heap, stacks and runtime structures, minus memory returned to the OS; not C allocations through cgo. Near the limit the pacer sets the heap goal from the limit instead of from `GOGC`; with `GOGC=off`, the limit is the only trigger.

The trap is a live heap that itself approaches the limit. The same workload with `GOGC=off`, `GOMEMLIMIT=100MiB` and more live data, 5 million requests, two runs per row:

| Live heap | GC cycles | GC CPU | Wall time | Peak RSS |
|---|---|---|---|---|
| 48 MiB | 27 | 9–11% | 1.0–1.3 s | 97–98 MB |
| 64–65 MiB | 47–48 | 19–22% | 1.2–1.5 s | 102 MB |
| 81–84 MiB | 118–188 | 41–51% | 2.2–3.6 s | 98–117 MB |
| 93 MiB | 104–106 | 38–39% | 2.0–3.1 s | 130–140 MB |

At 48 MiB live the limit is nearly free. At 84 MiB the collector runs several times as often under a ceiling with little room above the live data, and the job takes two to three times as long: thrashing, which the guide warns is often worse than an out-of-memory kill. At 93 MiB the heap goes over the limit (130 to 140 MB of RSS): the limit is *soft* by design. The runtime caps GC CPU at roughly 50% over a window of `2 * GOMAXPROCS` CPU-seconds (the guide gives both numbers) and lets the heap past the limit once the cap binds, so a misconfigured limit costs at most about half the CPU instead of stalling the program. On four Ps this workload stayed under the cap; on one P, `/gc/limiter/last-enabled:gc-cycle` reported the limiter engaged at cycle 86.

The guide's "Suggested uses", which is the closest thing to an official recommendation:

- **Do** use it when the program has its memory to itself, as in a container, leaving 5 to 10% of headroom for memory the runtime does not know about: hence `GOMEMLIMIT` at about 90% of the container limit.
- **Don't** set `GOGC=off` with a limit if the program shares that memory with independent programs.
- **Don't** use a limit where you do not control the environment, such as a CLI tool whose memory follows its inputs.
- **Don't** use a limit to avoid OOMs when the program already lives close to its environment's limit: that trades a crash for a severe slowdown. Raise the container limit, or lower `GOGC`, which the guide calls a much cleaner trade-off.

## Containers: the limit the runtime does not read

Go 1.25 taught the runtime to read the cgroup *CPU* limit (the next lesson). There is no equivalent for memory: the Go 1.25 to 1.27 release notes mention none, and the opening's first line, printed inside a 64 MiB cgroup, is `math.MaxInt64`: no limit. The kernel's OOM killer is the only thing that knows the container's size; the [virtual memory lesson](/learn/systems/operating-systems/virtual-memory) explains what it charges to the cgroup and how it picks a victim.

So you set it yourself. In the deployment, as an environment variable next to the memory limit: `GOMEMLIMIT=460MiB` for a 512 MiB container. (Kubernetes' downward API can inject `limits.memory` through `resourceFieldRef`, as its page "Expose Pod Information to Containers Through Environment Variables" shows, but that is 100% of the limit, with no headroom.) Or at start-up, from the cgroup:

```go
// setMemoryLimitFromCgroup sets the Go memory limit to fraction of the
// cgroup v2 memory limit, unless GOMEMLIMIT is set or there is no limit.
func setMemoryLimitFromCgroup(fraction float64) (int64, error) {
	if os.Getenv("GOMEMLIMIT") != "" {
		return debug.SetMemoryLimit(-1), nil // the operator's choice wins
	}
	cg, err := os.ReadFile("/proc/self/cgroup") // "0::/path/of/the/cgroup"
	if err != nil {
		return 0, err
	}
	path := strings.TrimSpace(strings.TrimPrefix(string(cg), "0::"))
	raw, err := os.ReadFile("/sys/fs/cgroup" + path + "/memory.max")
	if err != nil {
		return 0, err
	}
	s := strings.TrimSpace(string(raw))
	if s == "max" {
		return debug.SetMemoryLimit(-1), nil // no limit to respect
	}
	limit, err := strconv.ParseInt(s, 10, 64)
	if err != nil {
		return 0, err
	}
	debug.SetMemoryLimit(int64(float64(limit) * fraction))
	return debug.SetMemoryLimit(-1), nil
}
```

A negative argument to `SetMemoryLimit` reads the limit without changing it; this version handles cgroup v2 only. The opening's program with `-cgroup-limit`, which calls it with 0.9:

```text
GOMEMLIMIT as the runtime sees it: 60397977 bytes
 1347ms live= 28 MiB goal= 48 MiB rss= 52 MiB gcs=48
 1878ms live= 39 MiB goal= 48 MiB rss= 53 MiB gcs=60
 2466ms live= 46 MiB goal= 47 MiB rss= 53 MiB gcs=109
 3087ms live= 44 MiB goal= 47 MiB rss= 52 MiB gcs=172
finished
```

(lines in between cut). At 1.3 s the goal stops following twice the live heap and holds at 48 MiB, and the program finishes with 44 MiB live. The last column is the price: about 100 collections a second near the limit, against 15 at the start. The limit turned an OOM kill into CPU; if the live heap keeps growing, it buys a slower failure and the metrics to see it coming, nothing more.

## Reading what the runtime is doing

Four sources, from coarse to precise:

- **`GODEBUG=gctrace=1`**, one line per cycle on stderr; [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) decodes every field.
- **`runtime/metrics`**, read without stopping the world. On Go 1.27: `/gc/heap/live:bytes` against `/gc/heap/goal:bytes` and `/gc/gomemlimit:bytes` (is the goal near the limit, and is a limit set at all?), `/cpu/classes/gc/total:cpu-seconds` and `/cpu/classes/gc/mark/assist:cpu-seconds` (what GC costs, and how much of it requests pay), `/gc/limiter/last-enabled:gc-cycle` (did the CPU cap ever bind?). `/gc/pauses:seconds` is documented as deprecated in favour of `/sched/pauses/total/gc:seconds`.
- **`runtime.ReadMemStats`**, which stops the world for a consistent snapshot: every few seconds at most.
- **Profiles**, below.

### Why RSS is not the heap

The kernel charges the container for resident pages, and the runtime's heap figure is a different number. After a spike of 200 MiB in 32 KiB buffers of which one in eight survived, in a 400 MiB cgroup:

```text
during the spike       HeapAlloc= 200 HeapInuse= 201 HeapIdle=   6 HeapReleased=   6 StackInuse= 0 Sys= 214 RSS= 205 (MiB)
after GC               HeapAlloc=  25 HeapInuse=  26 HeapIdle= 181 HeapReleased=   5 StackInuse= 0 Sys= 214 RSS= 205 (MiB)
idle, 3s               HeapAlloc=  25 HeapInuse=  26 HeapIdle= 181 HeapReleased=   5 StackInuse= 0 Sys= 214 RSS= 205 (MiB)
light traffic, 1s      HeapAlloc=  49 HeapInuse=  49 HeapIdle= 157 HeapReleased= 149 StackInuse= 0 Sys= 214 RSS=  61 (MiB)
light traffic, 3s      HeapAlloc=  42 HeapInuse=  42 HeapIdle= 164 HeapReleased= 150 StackInuse= 0 Sys= 214 RSS=  60 (MiB)
after FreeOSMemory     HeapAlloc=  25 HeapInuse=  26 HeapIdle= 181 HeapReleased= 181 StackInuse= 0 Sys= 214 RSS=  30 (MiB)
```

(one line cut). Trace it. The collection freed 175 MiB of objects, but their spans became `HeapIdle`: free for Go to reuse, still resident. Idle for three seconds, RSS stayed at 205 MiB. Once light traffic brought cycles back, the background scavenger returned 144 MiB to the kernel within a second. `debug.FreeOSMemory` forces a collection and returns everything it can; it is a diagnostic, not a fix. `Sys` never falls: the guide's "A note about virtual memory" explains that the runtime never unmaps what it mapped, it releases the physical pages under it. The other gaps between heap and RSS are goroutine stacks (about 2 KiB each), the runtime's own structures and the binary, fragmentation in a non-moving heap (one live object pins its span), and C allocations. Old dashboards need one sentence of history: Go 1.12 released memory with `MADV_FREE`, which the kernel reclaims lazily, keeping RSS high, and Go 1.16 switched back to `MADV_DONTNEED` by default, so RSS falls when the scavenger runs.

### The heap profile's four views

How to capture a heap profile, from a benchmark or a running service, is in [fuzzing, benchmarks and profiling](/learn/go/testing-and-tooling/fuzzing-benchmarks-and-profiling). What matters here is which of its four sample types answers your question (switch with `go tool pprof -sample_index=…`):

| Sample type | Measures | The question it answers |
|---|---|---|
| `inuse_space` | Bytes live at the last GC, by allocation site | What holds memory now? (a leak, an OOM) |
| `inuse_objects` | Objects live at the last GC | What makes the live heap expensive to mark? (many small pointerful objects) |
| `alloc_space` | Bytes allocated since start | What drives GC frequency? |
| `alloc_objects` | Objects allocated since start | What drives `mallocgc` CPU? |

The guide's "Heap profiling" section names `alloc_space` the most useful view for reducing GC costs, because it maps directly to allocation rate. An OOM investigation starts from `inuse_space`. Profiles are sampled (one sample per 512 KiB allocated by default, `runtime.MemProfileRate`), enough for hot spots and not for counting.

## `sync.Pool`: amortising allocation, carefully

`sync.Pool` caches allocated objects for reuse by otherwise independent goroutines. Its documentation gives the purpose, amortising allocation across many clients to relieve the collector, and the canonical user, `fmt`. The semantics decide how to use it:

- **Items vanish.** Any item may be removed at any time without notice. At each GC, the pool's contents move to a *victim cache* and the previous victim is dropped, so an item survives one cycle unused and not two (the victim cache arrived in Go 1.13, before which every GC emptied every pool).
- **Per-P caches.** Each P has a private slot and a shared queue; `Get` tries its own P first and steals from others, so the common path takes no lock.
- **No identity.** You may get back any item, in any state, or a fresh one from `New`.

The pattern that follows:

```go
func writeEvent(w io.Writer, e *Event) error {
	buf := bufPool.Get().(*bytes.Buffer)
	buf.Reset() // whatever the last user left is not ours
	buf.WriteString(strconv.FormatInt(e.ID, 10))
	buf.WriteByte(' ')
	buf.WriteString(e.Kind)
	buf.WriteByte(' ')
	buf.WriteString(e.Detail)
	buf.WriteByte('\n')
	_, err := w.Write(buf.Bytes()) // the bytes are used up before Put
	if buf.Cap() <= maxPooledBuffer {
		bufPool.Put(buf) // a buffer that grew huge is not the same shape: drop it
	}
	return err
}
```

Get, reset, use, finish with every byte, put back if it is still the expected size. The size check is `fmt`'s own: its printer drops any buffer over 64 KiB instead of pooling it, under a comment (citing Go issue 23199) that proper use of a pool requires each entry to have about the same memory cost. Without it, one 64 MiB event leaves a 64 MiB buffer cycling through the pool, handed to every small event after it: measured on one P after 1,000 small events, 64 MiB still held without the check, 0 with it.

Is it worth it? Four goroutines on four Ps, median of five runs:

| Benchmark | ns/op | Allocations |
|---|---|---|
| 64-byte struct, `new` | 15 | 1 (64 B) |
| 64-byte struct, pool | 2 | 0 |
| 64 KiB buffer, `make` | 3,500–4,500 | 1 (64 KiB) |
| 64 KiB buffer, pool of `*[64<<10]byte` | 60 | 0 |
| 64 KiB buffer, pool of `[]byte` | 67 | 1 (24 B) |

The pool wins both, and the struct row is its best case: each goroutine gets back from its own P's private slot what it put there a moment ago. It saves about 13 ns per object; at 10,000 requests a second with ten such objects each, that is 1.3 ms of CPU per second, a tenth of a percent of a core, bought with a reset you must never forget and a reference you must never keep. The 64 KiB row is where pools earn their place: allocations above 32 KiB take the allocator's slower path, must be zeroed and bring the next GC 64 KiB closer. The last row is a pool that hurts: putting a slice, not a pointer, boxes its header into an `any` and allocates on every `Put`, which staticcheck reports as SA6002, "argument should be pointer-like to avoid allocations".

Arenas, which a reader may find in old talks, are not an alternative. The `arena` package still exists in Go 1.27 only behind `GOEXPERIMENT=arenas`, and its proposal (Go issue 51317) has been on hold indefinitely since January 2023, with its author advising against production use.

## Leaks in a language with a garbage collector

The collector frees what is unreachable. Every leak in Go is memory that something still reaches:

- **Goroutines.** A blocked goroutine's stack is a root; [goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes) covers the shapes.
- **Maps that never shrink.** Deleting keys does not give back a map's table. Measured: a map of 1,000,000 sessions held 112 MiB; after deleting all but 1,000 it still held 112 MiB; copying the survivors into a new map held under 1 MiB. A cache with churn needs periodic rebuilding or a bound.
- **Slices pinning arrays.** A small sub-slice keeps its whole backing array alive; [zero values and composite types](/learn/go/the-go-way/zero-values-and-composite-types) shows it and the `slices.Clone` fix.
- **Caches and timers without bounds.** A map keyed by user ID with no eviction grows with your user count. Timers used to be a classic: before Go 1.23, a `time.After` inside a `select` loop created a timer per iteration that was not collected until it fired, so a one-minute timeout in a loop handling 10,000 messages a second kept about 600,000 timers alive. Since Go 1.23 unreferenced timers and tickers are collectable at once (for modules that declare `go 1.23` or later; Go 1.27 removed the `asynctimerchan` setting that restored the old behaviour).
- **Finalizers and cleanups.** `runtime.SetFinalizer` resurrects its object and never runs if the object is in a cycle; `runtime.AddCleanup`, added in Go 1.24, does neither and is what the guide recommends for new code, as a fallback behind an explicit `Close`, never instead of one.

## What the community settled on, and where it still argues

The settled part is measurement first. The guide's "Optimization guide" says to confirm the GC is a major cost before optimising for it, then to reduce allocations where the heap profile points. Google's Go style guide agrees from the readability side: its best practices on "Size hints" say most code needs no preallocation and that size hints pay when combined with empirical analysis, and its decisions on "Receiver type" call the value-or-pointer performance debate a source of misinformation, to be settled by profiling both with a realistic benchmark. Go Code Review Comments, "Receiver Type", grants that a value receiver can reduce garbage and says not to choose one for that reason without profiling first. In containers, setting `GOMEMLIMIT` from the container limit with the guide's 5 to 10% headroom is standard practice.

The arguments:

- **`GOGC=off` with a limit, or `GOGC=100` with a limit?** One camp turns `GOGC` off in dedicated containers: the guide calls that configuration a maximisation of resource economy, collecting only as often as the limit demands, and the table above showed it holding peak memory lowest. The other camp keeps `GOGC` at its default, so a service with a small live heap does not sit at its limit all day, which hides growth from dashboards and leaves no margin for a spike. This course's position: `GOMEMLIMIT` at about 90% of the container limit and `GOGC` at 100; raise `GOGC` or turn it off only for a dedicated container whose live heap sits well under the limit, after measuring.
- **Pool by default, or never?** Some codebases pool every request object; others never pool, citing the bugs. The position here: pool large buffers on hot paths a profile names, with the size guard, and leave small structs to the allocator.
- **Set the limit in code or in the deployment?** Code cannot be forgotten in a new manifest; an environment variable is visible to the operator and changes without a rebuild. Either is defensible; code silently overriding the operator is not, which is why the function above checks `GOMEMLIMIT` first.

## When to break the rule

- **Short-lived processes.** A CLI that runs for two seconds and allocates a bounded amount can set `GOGC=off` and let the process exit free everything. Never set a memory limit in a tool whose inputs you do not control.
- **Code off the hot path.** `fmt.Sprintf` in a startup routine or an error path is the clearest code, and its three allocations will never appear in a profile; a nil slice that grows is what Google's guide calls the default. Readability wins until the profile says otherwise.
- **Batch jobs that hold a big live heap.** A job that loads 20 GiB of reference data and computes over it pays a full mark of 20 GiB every cycle; raising `GOGC` (with a memory limit as a ceiling) trades spare memory for most of that CPU.

## How it fails in production

**OOM kills under a container limit.** Symptom: pods restart with exit code 137 and `OOMKilled` in `kubectl describe`, often during cache warm-up or a traffic spike, while the service's own heap dashboard never showed it near the limit. Diagnosis: `/gc/gomemlimit:bytes` reports `math.MaxInt64`; `gctrace` or `/gc/heap/goal:bytes` shows goals above the container limit; an `inuse_space` profile shows what is live. Fix: `GOMEMLIMIT` at 90% of the limit; if the live heap alone is near the limit, raise the limit or shrink the live data, because the limit only converts the crash into CPU.

**GC CPU at 30% after a traffic increase.** Symptom: CPU and p99 rise faster than traffic; a CPU profile shows `runtime.gcBgMarkWorker` and `runtime.gcAssistAlloc` near the top. Diagnosis: allocation rate scaled with traffic while the live heap, and so the heap goal, did not, so cycles came proportionally more often; or the live heap has grown to near `GOMEMLIMIT` (`/gc/heap/live` against `/gc/gomemlimit`). Fix: an `alloc_space` profile and the fixes above for its top sites; then a higher `GOGC` if memory allows, or more memory if the limit binds.

**RSS that never comes down.** Symptom: after a spike, RSS stays at its peak for hours, and memory-based autoscaling never scales in. Diagnosis: `HeapIdle - HeapReleased` is large (memory Go has freed but kept) or `inuse_space` shows a map or cache that was filled and never shrank. Fix: for retained idle memory, nothing is wrong, and the scavenger returns it as cycles run; for a map that only grows, rebuild it or bound it; do not ship a timer that calls `debug.FreeOSMemory`.

## What a reviewer flags

- **A container manifest with a memory limit and no `GOMEMLIMIT`.** Fix: about 90% of the limit, set in one place.
- **`fmt.Sprintf` building keys or log lines on a hot path.** Fix: `strconv.Append*` into a buffer, or `strings.Builder`, once a profile has named the line.
- **On a path the profile names, `append` in a loop of known length into a nil slice, or a map filled from a slice without a size hint.** Fix: `make` with the length.
- **`s += …` in a loop.** Fix: `strings.Builder`, sized with `Grow` when the length is known.
- **A pool item used without `Reset`, a slice of a pooled buffer returned to the caller, or no size check before `Put`.** Fix: reset on `Get`, copy out what outlives the call, drop oversized items.
- **A `[]byte` put into a `sync.Pool`.** Fix: pool a pointer (`*bytes.Buffer`, `*[N]byte`); SA6002 reports it.
- **A long-lived map used as a cache with deletes and no rebuild.** Fix: a bound, an eviction policy, or periodic copying.
- **`debug.FreeOSMemory` or `runtime.GC` on a timer.** Fix: remove it, and set `GOMEMLIMIT` if the goal is to stay under a ceiling.

## Exercises

The sandbox runs WebAssembly on one processor, with no cgroups or profiler, so the container experiments are for "Try it locally". Allocation counts are deterministic there: `testing.AllocsPerRun` gave the same numbers under WASI as natively.

```exercise
id: keys-without-garbage
title: "Fix it: one allocation per cache key"
prompt: |
  `Keys` builds the cache key `"<tenant>/<id>"` for every order in a
  request, and a heap profile of the service puts it at the top of
  `alloc_objects`: for 1,000 IDs it makes 3,009 allocations, three per key
  and nine more for the slice growing.

  Make it allocate only what the result needs: one string per key and one
  backing array for the slice, so at most `len(ids) + 1` heap allocations
  per call. The keys must not change, including for negative IDs and long
  tenant names.

  Done when the tests pass. Do not import `unsafe`: a key built over a
  shared, reused buffer would change under its caller.
languages: [go]
starter:
  go: |
    package exercise

    import "fmt"

    // Keys returns the cache key "<tenant>/<id>" for each order ID, in order.
    func Keys(tenant string, ids []int) []string {
    	var keys []string
    	for _, id := range ids {
    		keys = append(keys, fmt.Sprintf("%s/%d", tenant, id))
    	}
    	return keys
    }
test_file:
  go: |
    package exercise

    import (
    	"slices"
    	"strings"
    	"testing"
    )

    // orderIDs returns n realistic order IDs: six digits, so none of them is
    // small enough for the runtime's table of preallocated small integers.
    func orderIDs(n int) []int {
    	ids := make([]int, n)
    	for i := range ids {
    		ids[i] = 100_000 + 7*i
    	}
    	return ids
    }

    func TestKeysAreTenantSlashID(t *testing.T) {
    	got := Keys("acme", []int{104_233, 0, -17, 9_000_000_001})
    	want := []string{"acme/104233", "acme/0", "acme/-17", "acme/9000000001"}
    	if !slices.Equal(got, want) {
    		t.Errorf("Keys = %q, want %q", got, want)
    	}
    }

    func TestNoIDsGiveNoKeys(t *testing.T) {
    	if got := Keys("acme", nil); len(got) != 0 {
    		t.Errorf("Keys(%q, nil) = %q, want no keys", "acme", got)
    	}
    }

    func TestALongTenantIsKeptWhole(t *testing.T) {
    	tenant := strings.Repeat("t", 100)
    	got := Keys(tenant, []int{123_456})
    	if want := tenant + "/123456"; len(got) != 1 || got[0] != want {
    		t.Errorf("Keys with a 100-byte tenant = %q, want [%q]", got, want)
    	}
    }

    func TestOneAllocationPerKeyPlusOneForTheSlice(t *testing.T) {
    	for _, n := range []int{1, 10, 1000} {
    		ids := orderIDs(n)
    		var keys []string
    		allocs := testing.AllocsPerRun(20, func() { keys = Keys("acme", ids) })
    		if limit := float64(n + 1); allocs > limit {
    			t.Errorf("Keys of %d IDs made %.0f heap allocations, want at most %.0f (one per key string, one for the slice)", n, allocs, limit)
    		}
    		if len(keys) != n {
    			t.Fatalf("Keys of %d IDs returned %d keys", n, len(keys))
    		}
    	}
    }
forbid:
  - pattern: '"unsafe"'
    message: "unsafe.String over a reused buffer would make every key share, and later change, the same bytes. Each key needs its own string."
hints:
  - "Where do the three allocations per key come from? Two are the arguments `fmt` boxes into interfaces; one is the result."
  - "`strconv.AppendInt` appends the digits to a byte slice you own. A `make([]byte, 0, 64)` that never leaves the loop body lives on the stack."
  - "`tenant + \"/\" + strconv.Itoa(id)` is still two allocations per key: `Itoa` makes a string of its own before the concatenation copies it."
```

```exercise
id: pooled-invoice-buffer
title: "Fix it: a pooled buffer that leaks one invoice into the next"
prompt: |
  `RenderCSV` renders an invoice into a buffer from a `sync.Pool`, because
  a profile showed the buffers. The first invoice after start-up always
  renders correctly. After that, customers have started seeing each
  other's line items.

  Fix the pool's use, keeping the pool:

  - every call renders only its own lines;
  - the slice a call returns must stay correct after later calls;
  - a buffer that grew past 64 KiB (one huge invoice) is dropped rather
    than put back, so it is not handed to every small invoice afterwards.

  Done when the tests pass. Each test runs in its own process, and the
  sandbox has one processor, so the pool hands a buffer straight back to
  the next caller: exactly the reuse that exposes these bugs.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"bytes"
    	"strconv"
    	"sync"
    )

    // Line is one row of an invoice.
    type Line struct {
    	SKU   string
    	Qty   int
    	Cents int64
    }

    // bufPool saves allocating a fresh buffer for every invoice.
    var bufPool = sync.Pool{New: func() any { return new(bytes.Buffer) }}

    // RenderCSV renders an invoice as CSV, one "sku,qty,cents" row per line.
    func RenderCSV(lines []Line) []byte {
    	buf := bufPool.Get().(*bytes.Buffer)
    	defer bufPool.Put(buf)
    	for _, l := range lines {
    		buf.WriteString(l.SKU)
    		buf.WriteByte(',')
    		buf.WriteString(strconv.Itoa(l.Qty))
    		buf.WriteByte(',')
    		buf.WriteString(strconv.FormatInt(l.Cents, 10))
    		buf.WriteByte('\n')
    	}
    	return buf.Bytes()
    }
test_file:
  go: |
    package exercise

    import (
    	"bytes"
    	"fmt"
    	"testing"
    )

    var (
    	alice = []Line{{SKU: "A-100", Qty: 2, Cents: 1999}, {SKU: "B-7", Qty: 1, Cents: 450}}
    	bob   = []Line{{SKU: "Z-9", Qty: 5, Cents: 100}}
    )

    const (
    	aliceCSV = "A-100,2,1999\nB-7,1,450\n"
    	bobCSV   = "Z-9,5,100\n"
    )

    func TestRendersOneRowPerLine(t *testing.T) {
    	if got := string(RenderCSV(alice)); got != aliceCSV {
    		t.Errorf("RenderCSV(alice) = %q, want %q", got, aliceCSV)
    	}
    }

    func TestAnEmptyInvoiceRendersNothing(t *testing.T) {
    	if got := RenderCSV(nil); len(got) != 0 {
    		t.Errorf("RenderCSV(nil) = %q, want nothing", got)
    	}
    }

    func TestASecondInvoiceContainsOnlyItsOwnRows(t *testing.T) {
    	RenderCSV(alice)
    	if got := string(RenderCSV(bob)); got != bobCSV {
    		t.Errorf("RenderCSV(bob) after RenderCSV(alice) = %q, want %q", got, bobCSV)
    	}
    }

    func TestAnEarlierResultSurvivesALaterRender(t *testing.T) {
    	first := RenderCSV(alice)
    	RenderCSV(bob)
    	if got := string(first); got != aliceCSV {
    		t.Errorf("RenderCSV(alice) changed to %q after RenderCSV(bob), want %q (does the result share memory with a pooled buffer?)", got, aliceCSV)
    	}
    }

    func TestAnOversizedBufferIsNotPutBack(t *testing.T) {
    	big := make([]Line, 5000) // about 80 KiB of CSV
    	for i := range big {
    		big[i] = Line{SKU: fmt.Sprintf("SKU-%06d", i), Qty: 1, Cents: 100}
    	}
    	if got := RenderCSV(big); !bytes.HasPrefix(got, []byte("SKU-000000,1,100\n")) {
    		t.Fatalf("RenderCSV(5000 lines) starts %q, want it to start with the first line", got[:min(len(got), 20)])
    	}
    	buf := bufPool.Get().(*bytes.Buffer)
    	if c := buf.Cap(); c > 64<<10 {
    		t.Errorf("after an 80 KiB invoice the pool handed out a buffer of capacity %d bytes, want at most %d: a buffer that grew past 64 KiB should be dropped, not pooled", c, 64<<10)
    	}
    }
hints:
  - "A pooled object arrives in whatever state its last user left it. What does `bytes.Buffer` offer to start over without giving up its capacity?"
  - "`buf.Bytes()` is a view of the buffer's own array, and that array goes back into the pool. The caller needs a copy: `bytes.Clone`."
  - "Fixing one bug can expose the next: once the buffer is reset, the result's sharing of the pooled array shows. Put the buffer back last, after copying the result out and checking its capacity."
```

## Try it locally

The programs behind this lesson's numbers are in the course repository under `solutions/examples/go/performance-and-production/memory-and-the-garbage-collector/`. With Go 1.27 on Linux, from that directory:

```bash
# Escape decisions and allocation counts for the three rewrites.
go build -gcflags=-m escape.go 2>&1 | grep -E 'escapes|moved'
go run escape.go

# The -benchmem table (about 20 seconds).
GOMAXPROCS=4 go run allocations.go

# The opening: OOM-killed in a 64 MiB cgroup, then fixed with a limit from the cgroup.
go build -o cachewarm cachewarm.go
systemd-run --user --scope -p MemoryMax=64M -p MemorySwapMax=0 ./cachewarm; echo "exit $?"
systemd-run --user --scope -p MemoryMax=64M -p MemorySwapMax=0 ./cachewarm -cgroup-limit

# The same with Docker instead of systemd.
CGO_ENABLED=0 go build -o cachewarm cachewarm.go
docker run --rm --memory=64m --memory-swap=64m -v "$PWD":/app:ro busybox /app/cachewarm; echo "exit $?"

# GOGC and GOMEMLIMIT: one line per setting.
go build -o gogc gogc.go
for g in 50 100 200 off; do GOMAXPROCS=4 GOGC=$g systemd-run --user --scope -q -p MemoryMax=512M ./gogc; done
GOMAXPROCS=4 GOGC=off GOMEMLIMIT=100MiB ./gogc -live 72 -requests 5000000

# RSS against the heap, sync.Pool, and a map that does not shrink.
go run rss.go
go run pool.go
go run mapshrink.go
```

Allocation counts and the OOM kill should match; times will vary. Add `GODEBUG=gctrace=1` to watch the goal chase the limit.

## Senior signals

- You explain GC cost as the guide does: CPU proportional to the live heap per cycle, cycles proportional to allocation rate, and `GOGC` as the exchange rate between them.
- You set `GOMEMLIMIT` to about 90% of every container's memory limit, know the runtime does not read the cgroup's memory limit on its own, and say why a limit near the live heap trades an OOM for thrashing.
- You start allocation work from an `alloc_space` profile, read `-gcflags=-m` for the named lines, and prove each fix with `-benchmem` or `AllocsPerRun`.
- You can account for the gap between RSS and the heap: idle spans not yet scavenged, stacks, runtime structures, fragmentation, cgo.
- You use `sync.Pool` for large, same-shaped buffers on hot paths, with reset on get, nothing retained after put, and a size guard, and you know pools empty across two GC cycles.
- You know which leaks the collector cannot fix: blocked goroutines, maps that never shrink, sub-slices, unbounded caches.

## Check yourself

```quiz
- q: >-
    A Go 1.27 service runs in a pod with `resources.limits.memory: 512Mi` and no `GOMEMLIMIT` or `GOGC` set. Its live heap is steady at 300 MiB. What happens?
  options: ["It is OOM-killed: the heap goal is about 600 MiB, and the runtime does not read the memory limit", "It runs at about 300 MiB, because garbage is freed when requests finish", "It runs at about 512 MiB, because Go 1.25 made the runtime read cgroup limits", "It runs slowly near 512 MiB, because the GC CPU limiter caps the heap"]
  answer: 0
  explanation: >-
    With GOGC=100 the next cycle starts when the heap reaches about twice the live heap, so the heap heads for roughly 600 MiB, and the kernel kills the container at 512 MiB. Go 1.25 made GOMAXPROCS respect the cgroup CPU limit; nothing reads the memory limit, which is why GOMEMLIMIT must be set. Garbage is not freed when a request ends but when a cycle runs, and the CPU limiter only matters once a memory limit is set.
- q: |-
    Which line is the bug a reviewer must flag in this pooled renderer?

    ```go
    func render(name string) []byte {
    	buf := bufPool.Get().(*bytes.Buffer)
    	defer bufPool.Put(buf)
    	buf.Reset()
    	buf.WriteString("hello, ")
    	buf.WriteString(name)
    	return buf.Bytes()
    }
    ```
  options: ["`defer bufPool.Put(buf)`, because Put must not be deferred at all", "`bufPool.Get()`, because the type assertion can panic", "`return buf.Bytes()`, because the slice is the pooled buffer's own memory", "`buf.Reset()`, because a pooled buffer is always empty"]
  answer: 2
  explanation: >-
    The returned slice points into the buffer that the deferred Put hands back to the pool, so the next render overwrites the caller's result. Copy it out (bytes.Clone or buf.String()) before the buffer goes back. Reset is required, not redundant, since a pooled item arrives as its last user left it; deferring Put is fine when nothing escapes, and the assertion cannot fail when New returns *bytes.Buffer.
- q: |-
    `tenant` and `id` are not constants. How many heap allocations does one call make on Go 1.27?

    ```go
    func cacheKey(tenant string, id int) string {
    	return fmt.Sprintf("%s/%d", tenant, id)
    }
    ```
  options: ["None, because the compiler inlines fmt.Sprintf", "One, for the formatted string that is returned", "Two: one for each argument, and none for the result", "Three: tenant and id boxed into interfaces, and the result"]
  answer: 3
  explanation: >-
    fmt.Sprintf takes ...any, so -gcflags=-m reports both tenant and id escaping to the heap when they are converted to interfaces, and the formatted string is a third allocation; AllocsPerRun measured 3. Writing the key with append and strconv.AppendInt into a stack buffer leaves one allocation, the result string. Small integer constants are boxed without allocating, which is why a quick test with literal arguments can show fewer.
- q: >-
    A dedicated container has a 1 GiB limit, GOMEMLIMIT=920MiB and GOGC=off. After a feature launch the live heap settles at 880 MiB. What do you expect to see?
  options: ["Lower GC CPU than before, because a full heap is collected in one pass", "OOM kills right away, because GOGC=off disables collection", "No change, because the limit guarantees the heap stays under 920 MiB", "Far more frequent GC cycles and much more GC CPU, as the pacer thrashes"]
  answer: 3
  explanation: >-
    With GOGC=off the limit is the only trigger, and with 880 MiB live there is little room under 920 MiB, so cycles come almost back to back; measured at a 100 MiB limit, live data near the limit multiplied cycles four- to sevenfold and took GC to 40 to 50% of CPU. The limit is soft: past a GC CPU cap of about 50% the heap may exceed it, which is why it is not a guarantee. GOGC=off does not disable collection while a limit is set. The guide's advice is to raise the container's memory rather than lean on the limit.
- q: >-
    You want to know which code to change to make garbage collection run less often. Which heap profile view answers that?
  options: ["inuse_objects, because object count sets the length of a pause", "alloc_objects, because the collector frees objects one at a time", "alloc_space, because allocation rate sets how often cycles run", "inuse_space, because it shows the bytes that are live right now"]
  answer: 2
  explanation: >-
    Cycles start when the heap has grown by GOGC percent, so the bytes allocated per second decide how often they come; alloc_space ranks call sites by bytes allocated since start, and the GC guide names it the most useful view for reducing GC cost. inuse_space answers what holds memory now, for leaks and OOMs; object counts relate to mark work and allocator CPU, not to how often cycles start.
- q: >-
    A map holds 1,000,000 sessions (112 MiB). A cleanup deletes all but 1,000 of them and a GC runs. On Go 1.27, roughly how much does the map still hold?
  options: ["Nothing at all until the next cycle sweeps the empty table", "About 112 KiB, proportional to the 1,000 entries left", "About 112 MiB, because deleting keys never shrinks a map", "About 56 MiB, because the map halves when it is mostly empty"]
  answer: 2
  explanation: >-
    Deletion clears slots but keeps the table, so the map still held 112 MiB when measured; only copying the 1,000 survivors into a new map (and dropping the old one) brought it under 1 MiB. Go's maps grow and never shrink, which is why long-lived caches with churn need a bound or a periodic rebuild.
```
