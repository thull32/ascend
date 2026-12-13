---
slug: the-scheduler-in-production
title: "The scheduler in production: GOMAXPROCS, CPU limits, blocking calls and latency tails"
description: What goes wrong with G, M and P under load and how you see it. CPU quotas and GOMAXPROCS, reproduced and measured. Go 1.25's container-aware default and the go.mod line that switches it off. Blocking system calls and thread growth, where tail latency comes from, the tools that tell the causes apart, and lock contention on many cores.
minutes: 40
difficulty: hard
tags: [go, golang, scheduler, gomaxprocs, cgroups, cfs-throttling, latency, execution-tracer, mutex-profile, contention, containers]
---
A Python service sizes its worker pool from the machine, because that is how Python gets parallelism:

```python
import os
from concurrent.futures import ProcessPoolExecutor

pool = ProcessPoolExecutor(max_workers=os.cpu_count())  # 32 on a 32-core node, whatever the pod's CPU limit
```

Ported to Go, the instinct survives as one line at the top of `main`, a line that old Go tutorials also taught, from the years before Go 1.5 when `GOMAXPROCS` defaulted to 1:

```go
	if *habit {
		// "Use every core": the line that sizes a Python worker pool from
		// os.cpu_count(), carried over. NumCPU counts the node's CPUs, not
		// the container's quota, and setting GOMAXPROCS by hand switches
		// off the runtime's own container-aware default.
		runtime.GOMAXPROCS(runtime.NumCPU())
	}
```

The lesson's `cpuserver` serves a handler that spends about 3 ms of CPU per request. Run it under a 2-CPU limit (`systemd-run --user --scope -p CPUQuota=200%`, the same CFS quota a Kubernetes CPU limit of 2 sets) on this lesson's machine, a 32-thread Ryzen 9 9950X3D under WSL2 with Go 1.27.5, and send it 1,000 requests, 8 at a time, from outside the cgroup:

```text
server: NumCPU=32 GOMAXPROCS=32
client: 1000 requests, 8 at a time: 760 req/s  p50=2.9ms p90=58.3ms p99=78.5ms max=81.9ms
server cpu.stat: nr_periods 19 nr_throttled 13 throttled_usec 8977024 nr_bursts 0
server: NumCPU=32 GOMAXPROCS=2
client: 1000 requests, 8 at a time: 785 req/s  p50=9.8ms p90=18.3ms p99=22.9ms max=23.4ms
server cpu.stat: nr_periods 17 nr_throttled 6 throttled_usec 11459 nr_bursts 0
```

The first run has the habit line; the second leaves `GOMAXPROCS` to the runtime. Throughput is the same, since the quota caps it. The tail is not: p99 was 77 to 80 ms with the habit and 22 to 24 ms without, in three runs each, and the kernel throttled the first server in 13 of 19 periods. The machine is shared, so every measurement in this lesson was repeated; these held to within a few milliseconds. The review comment: "Delete this line. The runtime already knows the CPU limit; this tells it to ignore it."

[Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) explained G, M and P and decoded a `schedtrace` line. This lesson is what goes wrong with them in production: CPU quotas, blocking system calls and threads, where tail latency comes from and the tools that separate the causes, and lock contention when cores multiply.

## CPU quotas: why 32 Ps on 2 CPUs freeze

A CPU limit is not a number of cores. The kernel's CFS bandwidth controller gives the cgroup a budget, here 200 ms of CPU time per 100 ms period, spendable on any cores; when the budget is gone, every thread in the cgroup waits for the next period. The [processes and threads lesson](/learn/systems/operating-systems/processes-and-threads) measured the raw effect with C threads. Trace it for the Go server:

1. Eight requests arrive. With 32 Ps, eight handlers run at once on eight threads. During a GC cycle the collector's dedicated mark workers, a quarter of `GOMAXPROCS`, add up to eight more.
2. Eight busy threads spend the 200 ms budget in 25 ms of wall time; with mark workers running, sooner.
3. The kernel stops every thread of the cgroup for the rest of the period, 75 ms or more. Requests that started early finish in 3 ms (the low p50); requests caught mid-flight when the budget ran out wait for the next period: the tail of up to 80 ms.
4. With 2 Ps, at most two goroutines run at a time. Requests wait in the run queue instead (p50 of 10 ms with eight in flight), but the budget is spent at the rate it refills and the process is never frozen.

`throttled_usec` reached 9 seconds in a run lasting about 1.3 s because the kernel adds up throttled time across CPUs. At 2 requests in flight, within the quota, both settings measured 2.8 ms at p50 and 3.4 ms at p99 with zero throttled periods: an oversized `GOMAXPROCS` only hurts when more than the quota's worth of work is runnable, which means at your traffic peaks.

To see it in production: `cpu.stat` in the container's cgroup directory (`nr_periods`, `nr_throttled`, `throttled_usec` in cgroup v2), or the same counters exported by cAdvisor as `container_cpu_cfs_throttled_periods_total` and `container_cpu_cfs_periods_total`. A throttled ratio above a few percent on a latency-sensitive service is worth an alert. Average CPU usage hides it completely: the throttled server's CPU graph shows exactly its limit, and that looks healthy.

## Go 1.25: GOMAXPROCS reads the quota

Until Go 1.25, `GOMAXPROCS` defaulted to the number of logical CPUs, so every Go service on a large node had this problem, and Uber's [automaxprocs](https://pkg.go.dev/go.uber.org/automaxprocs) (`import _ "go.uber.org/automaxprocs"`, which sets `GOMAXPROCS` from the cgroup quota at start-up) became a standard import. The Go 1.25 release notes, "Container-aware GOMAXPROCS", made it the runtime's own behaviour. The `runtime.GOMAXPROCS` documentation gives the exact rules on Go 1.27:

- The default is the minimum of the logical CPU count, the CPU affinity mask, and, on Linux, the cgroup's quota divided by its period (`cpu.max` in cgroup v2). A Kubernetes CPU *limit* sets that quota; a CPU *request* does not, and the runtime ignores requests.
- A fractional quota rounds **up**, and the default is never below 2 unless the machine has fewer than 2 CPUs.
- The runtime re-reads the limits and updates `GOMAXPROCS` at most once per second, so a resized pod adapts without a restart.
- Setting `GOMAXPROCS` yourself, with the environment variable or `runtime.GOMAXPROCS(n)`, switches off both the default and the updates; `runtime.SetDefaultGOMAXPROCS` turns them back on. `GODEBUG=containermaxprocs=0` and `updatemaxprocs=0` switch them off individually.

The trap is the last line of the documentation's "Default" section: both behaviours are off by default for **language version 1.24 and below**, and the language version is the `go` line in your `go.mod`, not the compiler you build with. Measured with the same Go 1.27.5 toolchain:

| CPU quota | `go 1.24` in `go.mod` | `go 1.27` in `go.mod` |
|---|---|---|
| 200% | 32 | 2 |
| 150% | 32 | 2 (1.5 rounded up) |
| 50% | 32 | 2 (the floor) |
| 350% | | 4 (3.5 rounded up) |

A team that upgrades its build image to Go 1.27 and leaves `go 1.24` in `go.mod` keeps the old behaviour. On older Go, or with an old `go` line, you still need `automaxprocs` or an explicit `GOMAXPROCS` in the deployment, set to the CPU limit. Either way, log `runtime.GOMAXPROCS(0)` at start-up; it is the cheapest check there is.

## Preemption, and what still holds a thread

Since Go 1.14 goroutines are asynchronously preemptible: the `sysmon` thread signals a goroutine that has run for 10 ms, and the runtime switches it out at almost any instruction (essentials measured a sleeping goroutine waking after 11 ms beside a spinning one). "Almost" is in the runtime's own comments: compiler-marked unsafe points such as the write barrier and other atomic sequences, `nosplit` functions, and code that is not Go at all. A goroutine inside a cgo call or a system call is not running Go code, so preemption does not apply: it holds its thread until the call returns.

That is fine for the CPU, because the scheduler detaches the P from a thread blocked in a system call and hands it, with its run queue, to another thread. It is not fine for the thread count. Five hundred goroutines that each block for 200 ms:

```text
sleep    500 goroutines blocked 200 ms each: took 200ms, peak OS threads 6
syscall  500 goroutines blocked 200 ms each: took 230ms, peak OS threads 512
bounded  500 goroutines blocked 200 ms each: took 6.21s, peak OS threads 26
```

`time.Sleep` parks the goroutine with the runtime, which needs no thread. A blocking system call (`syscall.Nanosleep` here, standing in for a slow disk read or a C library) pins one thread per call: 512 threads. The runtime crashes the process past `runtime/debug.SetMaxThreads`, whose documented default is 10,000; with the limit set to 100:

```text
runtime: program exceeds 100-thread limit
fatal error: thread exhaustion
```

What blocks a thread and what does not:

- **Network I/O** goes through the netpoller (epoll on Linux): the goroutine parks, the thread moves on. Ten thousand idle connections cost ten thousand parked goroutines and a handful of threads.
- **Regular file I/O** cannot use epoll, so every read and write is a blocking system call on a thread. Pipes and sockets opened through `os` use the netpoller.
- **cgo calls** hold their thread for the whole call, like a system call.
- **`runtime.LockOSThread`** wires a goroutine to its thread until unlocked, for C libraries and OS services that keep per-thread state; that thread runs nothing else meanwhile.

The fix for a fan-out of blocking calls is a bound on how many run at once, which the "bounded" row shows: 26 threads, at the price of 6.2 s instead of 0.2 s. The [errgroup lesson](/learn/go/concurrency/errgroup-and-bounded-parallelism) covers `SetLimit` and semaphores; here the reason for the bound is threads, not CPU.

## Where tail latency comes from

A Go service's p99 has five usual causes, each visible in a different place:

| Cause | Mechanism | Where it shows |
|---|---|---|
| GC assists and mark workers | Goroutines that allocate during marking must do mark work before continuing; dedicated workers take a quarter of the Ps | `/cpu/classes/gc/mark/assist:cpu-seconds`; `runtime.gcAssistAlloc` in a CPU profile; GC spans in a trace |
| A saturated run queue | More runnable goroutines than Ps: each waits for a P | `/sched/latencies:seconds`; the trace's scheduler-latency profile |
| CFS throttling | The quota runs out and the whole process stops | `cpu.stat`; never in Go's own metrics |
| Lock contention | Goroutines park on a `sync.Mutex` | Mutex profile; `/sync/mutex/wait/total:seconds` |
| Blocking calls without the netpoller | A file read or cgo call holds its thread | `syscall` profile of a trace; thread count |

The memory lesson covered the first row ([memory and the garbage collector](/learn/go/performance-and-production/memory-and-the-garbage-collector)). The second has a trap. Here is a probe goroutine that sleeps 1 ms, 200 times, and records how late each wake-up is, sharing `GOMAXPROCS=4` with *n* CPU-bound batch goroutines, beside the runtime's `/sched/latencies:seconds` histogram (time goroutines spent runnable before running; bucket upper bounds):

| Batch goroutines | Probe late, p50 | Probe late, p99 | `/sched/latencies` p50 | `/sched/latencies` p99 |
|---|---|---|---|---|
| 0 | 0.10 ms | 0.15 ms | ≤ 20 µs | ≤ 30–130 µs |
| 3 (one P left free) | 0.08–0.09 ms | 0.15 ms | ≤ 10 µs | ≤ 20–30 µs |
| 4 | 19.2 ms | 39.4 ms | ≤ 10 µs | ≤ 10–30 µs |
| 32 | 19.2 ms | 39.4 ms | ≤ 134–168 ms | ≤ 235–268 ms |

With four batch goroutines on four Ps, the probe woke 19 to 39 ms late, and `/sched/latencies` saw nothing. The delay is not in the run queue: a sleeping goroutine's timer is run by a P when that P next enters the scheduler, and a P running CPU-bound code enters it only when `sysmon` preempts it, in 10 ms steps. Network readiness is found by the same scheduler passes (and by `sysmon`'s periodic poll), so it can be held up the same way. With 32 batch goroutines the batch itself waits 134 to 268 ms for a P, which the metric does see, while the probe's lateness is unchanged because a goroutine woken by its timer goes into its P's next-to-run slot, ahead of the queue. Leaving one P free, three batch goroutines instead of four, brought the probe back to 0.1 ms.

The lesson: CPU-bound work that occupies every P delays timers, deadlines and network wake-ups by tens of milliseconds, and the scheduler metric will not tell you, because nothing was runnable yet. An execution trace shows it.

## The tools that tell the causes apart

- **The execution tracer.** [Fuzzing, benchmarks and profiling](/learn/go/testing-and-tooling/fuzzing-benchmarks-and-profiling) shows how to capture a trace from a test or from `/debug/pprof/trace`. `go tool trace` turns it into a timeline per P (late timers, GC phases, throttling as gaps where nothing ran) and into profiles: `go tool trace -pprof=sched trace.out` is the scheduler-latency profile, `-pprof=sync` the time blocked on synchronisation, `-pprof=syscall` the time in system calls. Since Go 1.25, `runtime/trace.FlightRecorder` keeps the last few seconds in a ring buffer, so a service can write out the trace of a slow request after it happened.
- **`runtime/metrics`.** On Go 1.27: `/sched/latencies:seconds`, `/sched/goroutines/runnable:goroutines` and `/sched/threads/total:threads` (the last two added in Go 1.26), `/sched/pauses/total/gc:seconds` (`/gc/pauses:seconds` is now documented as deprecated in its favour), `/sync/mutex/wait/total:seconds`, and `/sched/gomaxprocs:threads`, which belongs on every dashboard.
- **The mutex and block profiles**, off by default. `runtime.SetMutexProfileFraction(n)` reports on average one in *n* contention events; `runtime.SetBlockProfileRate(rate)` aims to sample one blocking event per *rate* nanoseconds spent blocked. Use a sampling rate, not 1, outside a test; the block profile also records blocking channel operations and `select`, so it answers "where do goroutines wait?" while the mutex profile answers "which lock makes them wait?".
- **`GODEBUG=schedtrace=1000`**, decoded in essentials: one line a second with the global and per-P run queues and the thread count. Crude, needs no code, and works on a binary you cannot rebuild.

Here is a mutex profile and a trace's sync and scheduler profiles from 64 goroutines hammering one lock on 4 Ps (the program is in the next section):

```text
$ go tool pprof -top contention mutex.pprof
Type: delay
      flat  flat%   sum%        cum   cum%
     1.69s 99.54% 99.54%      1.69s 99.67%  sync.(*Mutex).Unlock (inline)
         0     0% 99.54%      1.70s 99.78%  main.(*Counter).Inc
$ go tool trace -pprof=sync trace.out > sync.pprof && go tool pprof -top contention sync.pprof
  787.97ms 90.10% 90.10%   787.97ms 90.10%  main.(*Counter).Inc
$ go tool trace -pprof=sched trace.out > sched.pprof && go tool pprof -top contention sched.pprof
 4053.62ms 99.61% 99.61%  4068.66ms   100%  main.(*Counter).Inc
```

(headers and small rows cut). Read them as a set. The mutex profile charges the delay to `Unlock`: it records contention where the lock is released, against the holder that made others wait, so look at the callers (`Counter.Inc`). The sync profile shows 0.8 s parked on the lock. The scheduler profile shows 4 s spent runnable but not running, because every goroutine woken by an unlock then queues for one of four Ps. Lock contention and run-queue latency compound; the profiles separate them.

## Lock contention when cores multiply

A map behind one `sync.Mutex` is the first thing a busy service outgrows. The [sharing memory safely](/learn/go/concurrency/sharing-memory-safely) lesson covers the primitives; here is what core count and goroutine count do to them. `g` goroutines on 4 Ps increment counters for 1,024 route names, 400,000 operations, per-operation latency:

```go
type Counter struct {
	mu   sync.Mutex
	hits map[string]int
}

func (c *Counter) Inc(key string) {
	c.mu.Lock()
	c.hits[key]++
	c.mu.Unlock()
}
```

```go
// ShardedCounter spreads keys over 16 locks, so goroutines working on
// different keys rarely meet.
type ShardedCounter struct {
	seed   maphash.Seed
	shards [16]struct {
		mu   sync.Mutex
		hits map[string]int
		_    [48]byte // 8 + 8 + 48: each shard fills its own 64-byte cache line
	}
}
```

| Goroutines | One mutex: Mops/s | p99 | Mutex wait (summed) | 16 shards: Mops/s | p99 | p99.9 |
|---|---|---|---|---|---|---|
| 1 | 11–13 | 0.1 µs | 0 | 12–13 | 0.1 µs | 0.1 µs |
| 4 | 7.1–7.8 | 2.9–6.2 µs | 0.03 s | 12–15 | 1.0–1.4 µs | 20 µs |
| 16 | 4.9–5.3 | 83–92 µs | 0.3 s | 11–17 | 1.6–13 µs | 0.2–0.3 ms |
| 64 | 4.7–5.8 | 330–400 µs | 1.3–1.7 s | 13–24 | 0.7–8 µs | 0.8–1.3 ms |
| 256 | 4.7–6.4 | 1.1–1.5 ms | 6–9 s | 17–25 | 0.4–2.9 µs | 2.6–3.9 ms |

One lock gets *slower* as goroutines are added (13 down to 5 million operations a second), and its p99 grows a thousandfold, because every operation now includes a queue for the lock and, once woken, a queue for a P. Sharding by key restores throughput and keeps p99 in microseconds. Its p99.9 still reaches milliseconds at 256 goroutines, and that is not the lock: 256 runnable goroutines on 4 Ps means waiting for a P, which no lock design fixes.

Reads are subtler. An `RWMutex` lets readers in together, but `RLock` and `RUnlock` each update a shared reader count, so every core writes the same cache line. A read-mostly routing table, behind an `RWMutex` or as an immutable map swapped through an `atomic.Pointer`:

```go
func (r *Routes) Lookup(key string) int {
	r.mu.RLock() // every reader writes the RWMutex's reader count
	defer r.mu.RUnlock()
	return r.m[key]
}

// SnapshotRoutes replaces the whole map on every write; readers only load a pointer.
type SnapshotRoutes struct {
	m atomic.Pointer[map[string]int]
}

func (r *SnapshotRoutes) Lookup(key string) int {
	return (*r.m.Load())[key]
}
```

| Ps and readers | `RWMutex`: Mops/s | p50 | Snapshot: Mops/s | p50 |
|---|---|---|---|---|
| 1 | 12 | 0.04 µs | 13–16 | 0.03 µs |
| 4 | 16–33 | 0.08–0.16 µs | 49–62 | 0.03 µs |
| 8 | 20–24 | 0.25–0.31 µs | 76–97 | 0.03 µs |

The `RWMutex` stopped scaling at four cores and each read got six to eight times slower; the snapshot scaled with the cores. The mutex profile and `/sync/mutex/wait` both read zero for the `RWMutex`, because no reader ever waited: cache-line traffic appears only as CPU time inside `RLock` and `RUnlock` in a CPU profile. The snapshot's price is on the write side: each update copies the map, which suits a table changed by deploys, not one changed per request. On the scale of a 64-core node, the same arithmetic is why per-core designs (a shard per P, merged on read) exist; the standard library uses them internally, but has no public per-P API.

## Work that should not share the scheduler with requests

The batch rows above are the production shape: a nightly re-index, a report, an image transform running in the same process as the request handlers. Go has no priorities between goroutines, so the batch competes for Ps on equal terms. Three fixes, in order of strength:

- **Bound the batch below `GOMAXPROCS`.** A worker pool sized to leave at least one P free keeps timers and network wake-ups prompt (the 0.1 ms row):

```go
// batchWorkers is how many CPU-bound batch goroutines may share the process
// with latency-sensitive work: every P but one.
func batchWorkers() int {
	return max(1, runtime.GOMAXPROCS(0)-1)
}
```

- **Rate-limit it**, so it uses a fraction of the CPU even when Ps are free, and it cannot push the process into its quota.
- **Run it in another process or container** with its own CPU limit. The kernel then isolates the two, and the batch's throttling cannot freeze the request path. For anything that runs for minutes, this is the answer.

`runtime.Gosched()` sprinkled into the batch loop is not a fix: it lets other goroutines run sooner, but the batch still occupies every P between calls, and the code now depends on how often it remembers to yield.

## Big machines, NUMA and timers

On a two-socket server, memory attached to the other socket is slower to reach, and Go's runtime does nothing about it: the source of its scheduler and allocator contains no NUMA-aware placement, so goroutines move freely between Ps on either socket and the heap is spread across both. For most services the honest advice is to run more, smaller processes: several pods of 8 to 16 CPUs on a big node rather than one Go process with 128 Ps, which also keeps the GC's per-cycle cost, its dedicated workers and lock contention in proportion. If one process must span sockets, pinning it to one socket with `taskset` or the container runtime's cpuset (which the runtime reads through the affinity mask) is the lever.

Timers scale well: they live in per-P heaps since the Go 1.14 rework, whose release notes describe less lock contention and fewer context switches, and since Go 1.23 an unreferenced timer is garbage collected without being stopped. Their weak point is the one measured above: a timer fires only when a P gets to it.

## What the community settled on, and where it still argues

Settled: on Go 1.25 or later with a matching `go` line, do not set `GOMAXPROCS` at all; on older versions, `automaxprocs` or an explicit value equal to the CPU limit. Watch throttling, not average CPU. Bound concurrency around blocking calls. These positions come from the release notes and the `runtime` documentation more than from style guides, which rarely discuss the scheduler; Go Code Review Comments and Google's guide speak to synchronisation choices, not to runtime configuration.

The live argument is about CPU limits themselves. One camp removes CPU limits from latency-sensitive pods and sets only requests: no quota means no throttling, and the node's spare CPU absorbs peaks. Then the Go 1.25 default falls back to the node's CPU count, which is right for a pod allowed to burst onto the whole node but means 64 Ps, a quarter of them GC workers during marking, competing with every other pod. The other camp keeps limits for predictability and capacity planning, and sizes them to peak rather than average. This course's position: keep a CPU limit, let Go 1.25+ derive `GOMAXPROCS` from it, alert on throttled periods, and raise the limit (or remove it, setting `GOMAXPROCS` to the request explicitly) when the alert fires on a latency-sensitive service.

## When to break the rule

- **Set `GOMAXPROCS` lower than the limit** when a process is not alone in its container: a Go sidecar beside the main application, or a batch process that must leave room for another. Setting it explicitly also stops the automatic updates, which is what you want when you have decided.
- **Set it above the limit, briefly,** only with a measurement showing that the work is dominated by blocking calls that do not use the netpoller; usually a bound on those calls is the better fix.
- **`runtime.LockOSThread`** is right, despite the cost of a dedicated thread, for C libraries with thread-local state, some OS APIs (namespaces on Linux), and graphics or UI libraries that require a main thread.

## How it fails in production

**p99 latency jumps after a move to bigger nodes.** Symptom: same code, same CPU limit, p99 from 20 ms to 80 ms at peak; average CPU flat at the limit. Diagnosis: `nr_throttled` climbing in `cpu.stat`; the start-up log or `/sched/gomaxprocs:threads` shows `GOMAXPROCS` equal to the node's cores, because the service runs Go older than 1.25, has `go 1.24` or older in `go.mod`, or sets `GOMAXPROCS` itself. Fix: delete the manual setting and raise the `go` line, or `automaxprocs`, or `GOMAXPROCS` in the deployment equal to the limit.

**`fatal error: thread exhaustion` under load.** Symptom: the process dies with `runtime: program exceeds 10000-thread limit` during a spike. Diagnosis: the goroutine dump shows thousands of goroutines in `syscall` or in cgo calls (file I/O on a slow volume, a C library), and `/sched/threads/total:threads` rose with them; a container's PID limit, which counts threads, may be hit first. Fix: a semaphore or worker pool around the blocking calls sized to what the disk or library can actually serve; raising `SetMaxThreads` only moves the cliff.

**Timeouts and health checks fail while the service is busy but not overloaded.** Symptom: requests time out late, liveness probes fail, and Kubernetes restarts the pod during a batch job, though CPU is not at the limit. Diagnosis: an execution trace shows every P running batch goroutines for 10 ms slices and timers firing tens of milliseconds late; `/sched/latencies` looks fine. Fix: a batch pool of `GOMAXPROCS - 1` or fewer, or move the batch to its own process.

**Throughput falls as cores are added.** Symptom: a service scaled from 4 to 16 CPUs gets slower per request. Diagnosis: the mutex profile names one lock; for `RWMutex`-heavy code, a CPU profile shows time in `RLock`/`RUnlock` while the mutex profile is empty. Fix: shard by key, or publish immutable snapshots through `atomic.Pointer`.

## What a reviewer flags

- **`runtime.GOMAXPROCS(runtime.NumCPU())` or a `GOMAXPROCS` environment variable in a manifest.** Fix: delete it on Go 1.25+, after checking the `go` line.
- **A `go` line of 1.24 or older in a service's `go.mod` on a 1.25+ toolchain.** Fix: raise it, or know that the container-aware default is off.
- **A worker pool sized with `runtime.NumCPU()`.** Fix: `runtime.GOMAXPROCS(0)`, which reflects the quota; `NumCPU` is the node.
- **A goroutine per item around file I/O or a cgo call.** Fix: bound it; each in-flight call is a thread.
- **CPU-bound batch work started with one goroutine per core in a request-serving process.** Fix: leave a P free, or move it out of the process.
- **A hot `sync.Mutex` around a map that every request touches.** Fix: shard it, after the mutex profile confirms it.
- **An `RWMutex` protecting read-mostly data on a many-core service.** Fix: an immutable snapshot behind `atomic.Pointer`, when writes are rare.

## Exercise

The sandbox has one processor and no threads, so CPU quotas and thread counts are for "Try it locally". What it can judge exactly is concurrency itself: inside a `testing/synctest` bubble, simulated time makes "how many calls ran at once" and "how long did it take" deterministic.

```exercise
id: bounded-blocking-calls
title: "Fix it: a converter that can start a thread per file"
prompt: |
  `ConvertAll` converts every image in a batch by calling `convert`, which
  calls into a C imaging library through cgo. A cgo call holds its
  operating-system thread until it returns, so a batch of 10,000 images
  asks the runtime for 10,000 threads, and the process dies with
  `fatal error: thread exhaustion`.

  Make it run at most `MaxBlocking` calls to `convert` at once, and keep
  that many busy: 100 one-second conversions should take 13 seconds (not
  1, all at once as now, and not 100, one at a time). Every path is still converted exactly once, a failed conversion
  does not stop the others, the errors come back joined in path order,
  and no goroutine is left running when `ConvertAll` returns.

  Done when the tests pass. They run in a `testing/synctest` bubble, where
  the fake `convert` takes a simulated second and counts how many calls
  overlap.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"errors"
    	"sync"
    )

    // MaxBlocking is how many calls to convert may run at once. Each call blocks
    // in a system call, so each one holds an operating-system thread until it
    // returns.
    const MaxBlocking = 8

    // ConvertAll calls convert once for every path, concurrently, and returns
    // the errors joined in path order (nil if every call succeeded).
    func ConvertAll(paths []string, convert func(path string) error) error {
    	errs := make([]error, len(paths))
    	var wg sync.WaitGroup
    	for i, p := range paths {
    		wg.Go(func() {
    			errs[i] = convert(p)
    		})
    	}
    	wg.Wait()
    	return errors.Join(errs...)
    }
test_file:
  go: |
    package exercise

    import (
    	"errors"
    	"fmt"
    	"runtime"
    	"sync"
    	"sync/atomic"
    	"testing"
    	"testing/synctest"
    	"time"
    )

    // Each test runs in a synctest bubble: time is simulated, so a call that
    // "takes a second" costs nothing, and every goroutine is accounted for.

    // converter is a fake convert: each call takes a simulated second, the way a
    // call that blocks in the kernel holds its thread, and the converter records
    // how many calls were running at once.
    type converter struct {
    	running, peak atomic.Int32
    	mu            sync.Mutex
    	seen          map[string]int
    	fail          map[string]error
    }

    func (c *converter) convert(path string) error {
    	n := c.running.Add(1)
    	for {
    		p := c.peak.Load()
    		if n <= p || c.peak.CompareAndSwap(p, n) {
    			break
    		}
    	}
    	time.Sleep(time.Second)
    	c.running.Add(-1)
    	c.mu.Lock()
    	c.seen[path]++
    	c.mu.Unlock()
    	return c.fail[path]
    }

    func paths(n int) []string {
    	ps := make([]string, n)
    	for i := range ps {
    		ps[i] = fmt.Sprintf("img-%03d.png", i)
    	}
    	return ps
    }

    func TestConvertsEveryPathOnce(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		c := &converter{seen: map[string]int{}}
    		if err := ConvertAll(paths(20), c.convert); err != nil {
    			t.Fatalf("ConvertAll = %v, want nil", err)
    		}
    		for _, p := range paths(20) {
    			if c.seen[p] != 1 {
    				t.Errorf("%s was converted %d times, want 1", p, c.seen[p])
    			}
    		}
    	})
    }

    func TestNeverRunsMoreThanMaxBlockingAtOnce(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		c := &converter{seen: map[string]int{}}
    		ConvertAll(paths(100), c.convert)
    		if p := c.peak.Load(); p > MaxBlocking {
    			t.Errorf("%d calls to convert were running at once, want at most MaxBlocking (%d): each one holds an OS thread", p, MaxBlocking)
    		}
    	})
    }

    func TestKeepsMaxBlockingCallsBusy(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		c := &converter{seen: map[string]int{}}
    		start := time.Now()
    		ConvertAll(paths(100), c.convert)
    		// 100 one-second calls, 8 at a time: 13 rounds.
    		if took, want := time.Since(start), 13*time.Second; took != want {
    			t.Errorf("100 one-second conversions took %v, want %v (%d at a time, no fewer)", took, want, MaxBlocking)
    		}
    	})
    }

    func TestReturnsEveryErrorInPathOrder(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		errA, errB := errors.New("img-003.png: corrupt header"), errors.New("img-011.png: unsupported format")
    		c := &converter{seen: map[string]int{}, fail: map[string]error{"img-003.png": errA, "img-011.png": errB}}
    		err := ConvertAll(paths(30), c.convert)
    		if !errors.Is(err, errA) || !errors.Is(err, errB) {
    			t.Fatalf("ConvertAll = %v, want both conversion errors", err)
    		}
    		if got, want := err.Error(), errA.Error()+"\n"+errB.Error(); got != want {
    			t.Errorf("ConvertAll error = %q, want %q (in path order)", got, want)
    		}
    		if n := len(c.seen); n != 30 {
    			t.Errorf("converted %d of 30 paths, want all 30: a failure must not stop the others", n)
    		}
    	})
    }

    func TestNoPathsIsNotAnError(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		c := &converter{seen: map[string]int{}}
    		if err := ConvertAll(nil, c.convert); err != nil {
    			t.Errorf("ConvertAll(nil) = %v, want nil", err)
    		}
    	})
    }

    func TestLeavesNoGoroutinesBehind(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		c := &converter{seen: map[string]int{}}
    		ConvertAll(paths(50), c.convert)
    		synctest.Wait()
    		if n := runtime.NumGoroutine() - before; n != 0 {
    			t.Errorf("%d goroutines still running after ConvertAll returned, want 0", n)
    		}
    	})
    }
hints:
  - "A buffered channel of capacity `MaxBlocking` is a semaphore: send before a call starts, receive when it ends, and the ninth send waits."
  - "`errgroup.Group` from `golang.org/x/sync` has `SetLimit`; its `Go` waits for a free slot. Keep each error at its own index so the order survives."
  - "Taking the slot before starting the goroutine bounds the goroutines too; taking it inside bounds only the calls. Both pass: the limit that matters here is threads."
```

## Try it locally

The programs are in the course repository under `solutions/examples/go/performance-and-production/the-scheduler-in-production/`. On Linux with systemd (or Docker, with `--cpus=2` in place of the `systemd-run` scope), from that directory:

```bash
go build -o cpuserver cpuserver.go && go build -o loadgen loadgen.go

# The opening: the habit line against the runtime's default, under a 2-CPU quota.
systemd-run --user --scope -p CPUQuota=200% ./cpuserver -addr 127.0.0.1:47131 -for 6s -habit &
./loadgen -url http://127.0.0.1:47131/ -c 8 -n 1000; wait
systemd-run --user --scope -p CPUQuota=200% ./cpuserver -addr 127.0.0.1:47132 -for 6s &
./loadgen -url http://127.0.0.1:47132/ -c 8 -n 1000; wait

# The same server in a module whose go line is 1.24: GOMAXPROCS is the node's CPU count again.
mkdir -p old && cp cpuserver.go old/ && (cd old && printf 'module old\n\ngo 1.24\n' > go.mod && go build -o cpuserver .)
systemd-run --user --scope -p CPUQuota=200% old/cpuserver -addr 127.0.0.1:47133 -for 1s

# Threads for blocking calls, and the thread limit.
go run threads.go -mode sleep; go run threads.go -mode syscall; go run threads.go -mode bounded
go run threads.go -mode syscall -max-threads 100

# Timers starved by CPU-bound goroutines (each row takes a few seconds).
for n in 0 4 32; do GOMAXPROCS=4 go run schedlat.go -batch $n; done
GOMAXPROCS=4 go run schedlat.go -batch 32 -leave-one

# Contention, and the three profiles.
go build -o contention contention.go
for g in 1 4 16 64 256; do GOMAXPROCS=4 ./contention -g $g -mode mutex; done
GOMAXPROCS=8 ./contention -g 8 -mode rwmutex-read; GOMAXPROCS=8 ./contention -g 8 -mode snapshot-read
GOMAXPROCS=4 ./contention -g 64 -mode mutex -mutexprofile mutex.pprof -trace trace.out
go tool pprof -top contention mutex.pprof
go tool trace -pprof=sched trace.out > sched.pprof && go tool pprof -top contention sched.pprof
```

Each server exits by itself after six seconds. Expect the shapes to match (a throttled tail near the 100 ms period, hundreds of threads for blocking calls, timers late in roughly 10 ms steps) and the exact numbers to follow your machine.

## Senior signals

- You check `GOMAXPROCS` against the CPU limit in every service you own, know the Go 1.25 rules (minimum of CPUs, affinity and quota, rounded up, floor of 2, updated each second) and that a `go 1.24` line switches them off.
- You read CFS throttling from `cpu.stat` or `container_cpu_cfs_throttled_periods_total`, and you know average CPU cannot show it.
- You can explain why a blocking system call or cgo call costs a thread and a network read does not, and you bound fan-outs around them.
- You name the five sources of tail latency in a Go service and the tool that shows each, and you know `/sched/latencies` misses late timers.
- You confirm contention with the mutex profile before sharding, and you know an `RWMutex` can stop scaling without ever showing contention.
- You keep CPU-bound batch work from occupying every P of a latency-sensitive process, and move it to its own process when it runs long.

## Check yourself

```quiz
- q: >-
    A service is built with Go 1.27, and its go.mod says `go 1.24`. It runs in a pod with a CPU limit of 2 on a 32-core node and does not set GOMAXPROCS. What is GOMAXPROCS?
  options: ["32, because the go.mod language version keeps the old default", "2, because Go 1.25 and later read the cgroup CPU limit", "4, because the runtime doubles the quota for headroom", "1, because a pod limit below a whole node means one P"]
  answer: 0
  explanation: >-
    The container-aware default and its updates are off by default for language version 1.24 and below, and the language version is go.mod's go line, not the toolchain; measured, the same Go 1.27.5 build reported 32 with go 1.24 and 2 with go 1.27. The runtime never adds headroom, and its floor is 2, not 1.
- q: >-
    Under Go 1.27 with a `go 1.27` line, a container has a CPU limit of 1.5 (a quota of 150 ms per 100 ms) on a 32-CPU machine. What does GOMAXPROCS default to?
  options: ["1, because the quota is rounded down to whole CPUs", "1.5, because GOMAXPROCS accepts fractional values", "2, because the quota is rounded up to whole CPUs", "32, because fractional quotas are ignored"]
  answer: 2
  explanation: >-
    The runtime documentation says a quota that is not a whole number is rounded up, and that the default is never below 2 unless there are fewer than 2 CPUs; measured, 150% gave 2 and 350% gave 4. GOMAXPROCS is an integer count of Ps.
- q: |-
    A reviewer finds this at the start of `main` in a Go 1.27 service deployed with CPU limits. What should they ask for?

    ```go
    	if *habit {
    		// "Use every core": the line that sizes a Python worker pool from
    		// os.cpu_count(), carried over. NumCPU counts the node's CPUs, not
    		// the container's quota, and setting GOMAXPROCS by hand switches
    		// off the runtime's own container-aware default.
    		runtime.GOMAXPROCS(runtime.NumCPU())
    	}
    ```
  options: ["Move it into an init function so it runs before any goroutine", "Replace NumCPU with GOMAXPROCS(0) times two, for blocking calls", "Delete it, because it overrides the quota-aware default with the node's CPUs", "Keep it, because it makes the service use all the CPU it can get"]
  answer: 2
  explanation: >-
    NumCPU counts the node's CPUs, and setting GOMAXPROCS by hand turns off the runtime's container-aware default and its updates; measured under a 2-CPU quota it turned a 23 ms p99 into 79 ms through CFS throttling. Doubling for blocking calls misunderstands the model: a blocked system call releases its P, so extra Ps only add throttling. Running it earlier changes nothing.
- q: >-
    On 4 Ps, four goroutines run a CPU-bound batch loop. A handler goroutine sleeps for 1 ms. Measured on Go 1.27, roughly how late does it wake, and what does /sched/latencies show?
  options: ["About 20 to 40 ms late; the metric shows almost no wait", "It never wakes, because the batch loop holds every P", "About 1 ms late; the metric shows about 1 ms of wait", "About 0.1 ms late; the metric shows a long queue"]
  answer: 0
  explanation: >-
    A timer is run by a P when that P next enters the scheduler, and a P running CPU-bound code does so only when sysmon preempts it, in 10 ms steps; the probe woke 19 to 39 ms late. /sched/latencies measures time spent runnable, and the goroutine was not runnable until its timer ran, so the metric stayed in microseconds. It does wake, since asynchronous preemption exists since Go 1.14; leaving one P free brought it back to 0.1 ms.
- q: >-
    500 goroutines each wait 200 ms: once in time.Sleep, once in a blocking system call such as a read from a slow disk. How many OS threads does each version need at its peak?
  options: ["About 500 for time.Sleep, a handful for the system call", "About 500 for both, one thread per waiting goroutine", "A handful for time.Sleep, about 500 for the system call", "About GOMAXPROCS for both, since threads are capped by Ps"]
  answer: 2
  explanation: >-
    time.Sleep parks the goroutine in the runtime and frees its thread; measured, 6 threads at the peak. A blocking system call holds its thread for the whole call, and the scheduler hands the P to another thread so other goroutines keep running, so threads grow with the calls: 512 measured. GOMAXPROCS limits threads running Go code, not threads blocked in system calls.
- q: >-
    A read-mostly table behind a sync.RWMutex gets slower per read as a service moves from 4 to 8 cores. The mutex profile is empty. What explains it?
  options: ["Go's RWMutex lets only one reader in at a time on more than four cores", "Readers update a shared reader count, so the cache line bounces between cores", "A writer is holding the lock, but the profile is not sampling writers", "The mutex profile only records sync.Mutex, so the readers are blocked"]
  answer: 1
  explanation: >-
    RLock and RUnlock each write the RWMutex's reader count, so every core writes the same cache line even though no reader ever waits; measured, reads went from 0.04 µs alone to 0.25 to 0.31 µs on 8 cores, with zero mutex wait. The cost shows only as CPU time in a CPU profile. An immutable map published through atomic.Pointer scaled from 13 to 76 to 97 million reads a second.
```
