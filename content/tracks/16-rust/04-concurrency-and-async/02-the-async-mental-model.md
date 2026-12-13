---
slug: the-async-mental-model
title: "The async mental model: lazy futures, .await points and the runtime you choose"
description: Predict when Rust async code runs by treating futures as lazy values and .await as the only suspension point, choose between join! and spawn and between Tokio's runtime flavours, see a task starve a runtime and what Tokio's budget does about it, measure what a task costs against a thread and a goroutine, and compare the model with asyncio and goroutines honestly, function colouring included.
minutes: 50
difficulty: medium
tags: [rust, async, futures, tokio, runtime, asyncio, goroutines, function-colouring, languages]
---
A Python service builds a user's dashboard from two backend calls. The engineer who wrote it knows asyncio well: `create_task` starts the slow call at once, the second call runs while it is in flight, and the handler waits for both:

```python
async def dashboard(user_id: int):
    profile_task = asyncio.create_task(fetch_profile(user_id))  # scheduled now
    orders = await fetch_orders(user_id)
    profile = await profile_task
    return profile, orders
```

```text
   0 ms  fetch_orders starts
   0 ms  fetch_profile starts
 101 ms  done: user 7 with 2 orders
```

The profile takes 100 ms, the orders 50 ms, and the dashboard is ready in 101 ms (Python 3.14.7, on a 32-thread Ryzen 9 9950X3D under WSL2). Rust has no `create_task` in the language, so the first-month port keeps the shape and drops the call that looked like ceremony:

```rust
async fn dashboard(user_id: u64, t0: Instant) -> (Profile, Vec<u64>) {
    let profile = fetch_profile(user_id, t0); // "start" the profile fetch
    let orders = fetch_orders(user_id, t0).await;
    let profile = profile.await;
    (profile, orders)
}
```

```text
   0 ms  fetch_orders starts
  51 ms  fetch_profile starts
 153 ms  done: user 7 with 2 orders
```

It compiles without a warning and returns the right data, 50% later. The log says why: the profile fetch did not start when the comment says it did. The reviewer's comments:

1. **`fetch_profile(user_id, t0)` starts nothing.** Calling an `async fn` builds a future, a value that describes the work. The work begins when something polls it, and here that is the `.await` two lines later, after the orders have come back.
2. **Say where the concurrency is.** Two calls that should overlap belong in `tokio::join!` (or `try_join!` when they return `Result`). Nothing in the original tells the reader, or the compiler, that overlap was intended.
3. **The comment is the bug.** It describes JavaScript's or asyncio's semantics. In Rust, "start it now, wait later" is spelled `tokio::spawn`, and it has costs that `join!` does not.

## The idiom: concurrency is something you write down

```rust
async fn dashboard_joined(user_id: u64, t0: Instant) -> (Profile, Vec<u64>) {
    tokio::join!(fetch_profile(user_id, t0), fetch_orders(user_id, t0))
}
```

```text
   0 ms  fetch_profile starts
   0 ms  fetch_orders starts
 101 ms  done: user 7 with 2 orders
```

`join!` takes futures and polls all of them, inside the current task, until every one is ready. The overlap is now visible in the code, in one line, and it cannot be lost by reordering two `let`s.

This lesson builds the model that makes this predictable. [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) traced the machinery: an `async fn` compiles to a state machine, `poll` drives it, a waker asks for it to be polled again, and `Pin` keeps it in place. Here the question is the one you ask while reading or reviewing async code: *what runs when, on which thread, and what can happen in between?*

## Futures do nothing until polled

Three languages, three answers to "what does calling an async function do?":

| Language | Calling `f()` returns | The body starts | If nobody waits |
|---|---|---|---|
| JavaScript | A `Promise` | At once, up to its first `await` | It runs anyway; errors become unhandled rejections |
| Python (asyncio) | A coroutine object | When awaited, or when wrapped in `create_task` | Nothing runs; `RuntimeWarning: coroutine ... was never awaited` |
| Rust | A future (an `impl Future` value) | When first polled: by `.await`, `join!`, `select!` or a spawned task | Nothing runs; the compiler warns |

The JavaScript port of the opening is concurrent with no extra call, because a promise is already running when you get it:

```javascript
const profile = fetchProfile(7); // a Promise: already running
const orders = await fetchOrders(7);
const name = await profile;
```

```text
   0 ms  fetchProfile starts
   2 ms  fetchOrders starts
 102 ms  done: user 7 with 2 orders
```

Python's coroutines are lazy like Rust's; `create_task` is what makes them eager, by handing them to the event loop. Rust has the same split, with `tokio::spawn` in the role of `create_task`. Forget both the `.await` and the spawn, and the work silently does not happen:

```rust
async fn record_login(user_id: u64) {
    println!("login recorded for {user_id}"); // stands in for an INSERT
}

#[tokio::main]
async fn main() {
    record_login(7);
    println!("handler returned");
}
```

```text
warning: unused implementer of `Future` that must be used
 --> examples/forgot.rs:7:5
  |
7 |     record_login(7);
  |     ^^^^^^^^^^^^^^^
  |
  = note: futures do nothing unless you `.await` or poll them
  = note: `#[warn(unused_must_use)]` (part of `#[warn(unused)]`) on by default
```

```text
handler returned
```

The login is never recorded. The warning comes from `#[must_use]` on the `Future` trait, and `let _ = record_login(7);` silences it while keeping the bug; clippy's `let_underscore_future` (on by default) catches that form too ("non-binding `let` on a future"). The only legitimate way to drop a future unpolled is `drop(fut)`, written on purpose. Treat these warnings as errors in CI (`-D warnings`).

The laziness is a design decision, not an accident. A future that does nothing until polled can be created, stored, passed around, combined and dropped for free, which is what lets `join!`, `select!` and `timeout` be ordinary library code, and what makes cancellation a matter of dropping a value (the subject of [the next lesson](/learn/rust/concurrency-and-async/tasks-cancellation-and-structured-concurrency)). An eager promise has already started its side effects by the time you hold it; a Rust future has not.

## `.await` is the only place a task can be suspended

Inside a task, control can leave your function in exactly two ways: it returns, or it reaches an `.await` whose future is not ready. Between two `.await`s, your code runs to completion without any other task on the same thread getting a turn. That property is worth knowing precisely, because it buys less than it seems.

**What it buys.** On a single-threaded runtime, state that is never touched across an `.await` needs no lock. Tokio's `local` flavour (available without unstable flags in Tokio 1.54, with `spawn_local`) lets tasks share an `Rc<RefCell<_>>` safely, because no two tasks run at once and no borrow spans a suspension:

```rust
use std::cell::RefCell;
use std::rc::Rc;

#[tokio::main(flavor = "local")]
async fn main() {
    let hits = Rc::new(RefCell::new(0u64)); // not Send: fine on a single-threaded runtime
    let mut tasks = Vec::new();
    for _ in 0..3 {
        let hits = Rc::clone(&hits);
        tasks.push(tokio::task::spawn_local(async move {
            tokio::task::yield_now().await;
            *hits.borrow_mut() += 1; // no borrow is held across an .await
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    println!("hits: {}", hits.borrow());
}
```

```text
hits: 3
```

**What it does not buy.** First, on the multi-threaded runtime other tasks run *in parallel* on other worker threads, so shared state still needs `Send`, `Sync` and a lock or an atomic, exactly as with threads. Second, anything may happen *at* an `.await`: every other task may run, and the state you checked before it may be stale after it. That is the check-then-act bug from [the previous lesson](/learn/rust/concurrency-and-async/fearless-concurrency-for-real), and its second exercise. Third, a borrow held across an `.await` is held while other tasks run. With a `RefCell` that is a run-time panic:

```rust
use std::cell::RefCell;
use std::rc::Rc;

#[tokio::main(flavor = "local")]
async fn main() {
    let cart = Rc::new(RefCell::new(Vec::<u64>::new()));
    let a = Rc::clone(&cart);
    let first = tokio::task::spawn_local(async move {
        let mut items = a.borrow_mut();
        items.push(1);
        tokio::task::yield_now().await; // the borrow is still alive here
        items.push(2);
    });
    let b = Rc::clone(&cart);
    let second = tokio::task::spawn_local(async move {
        b.borrow_mut().push(3);
    });
    println!("{:?} {:?}", first.await.is_ok(), second.await.map_err(|e| e.is_panic()));
}
```

```text
thread 'main' (2761311) panicked at examples/refcell_await.rs:16:11:
RefCell already borrowed
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
true Err(true)
```

Clippy's `await_holding_refcell_ref` (on by default) reports this one ("this `RefCell` reference is held across an await point"), and its sibling `await_holding_lock` reports a `std::sync::MutexGuard` held across one. With a blocking mutex the failure is worse than a panic: the task holding the lock is suspended, and a task on the same worker that calls `lock()` blocks the thread that would have resumed it. Which mutex to use in async code, and how to keep guards off `.await`s, is the subject of [shared state in async](/learn/rust/concurrency-and-async/shared-state-in-async).

So read every `.await` in a review as "the world may change here", and every stretch between two of them as "nothing else on this thread runs until this finishes". Both readings matter, and the second leads to the scheduling rule below.

## Tasks and futures are different things

`join!` and `spawn` both give you concurrency. They differ in who owns the work and where it can run.

| | `join!` / `try_join!` / `select!` | `tokio::spawn` |
|---|---|---|
| What it creates | Nothing new: the futures become part of the current task's state machine | A *task*: a heap allocation the scheduler owns |
| Where it runs | Wherever the current task runs; one thread at a time | Any worker; in parallel with the caller on the multi-thread runtime |
| Bounds | None beyond what the caller has | `Future + Send + 'static`: it may move between threads and outlive the caller |
| Borrowing | Can borrow the caller's locals | Must own everything (`move`, `Arc`, clones) |
| If the caller stops waiting | The futures are dropped with it | The task keeps running (the handle detaches it) |
| Panics | Unwind through the caller | Caught; `JoinHandle::await` returns a `JoinError` |

The rule that follows: use `join!` for a fixed set of things this request needs, and `spawn` for a unit of work with its own lifetime, such as something that must finish even if the request is abandoned, or CPU work that should run on another core. Spawning by default is the Python habit `create_task` builds, and it costs more than an allocation: a spawned task is not tied to the request, so you now owe it an owner and a way to stop, which is the next lesson's subject. How a panic becomes a `JoinError` is in [errors as values](/learn/rust/errors-and-types/errors-as-values).

## The executor: Tokio's runtimes

Rust the language has futures and `.await` and nothing that polls them: there is no event loop in the standard library. A runtime is a crate you choose, and Tokio, the one nearly every service uses, comes in flavours with different costs.

**Multi-thread** (the default for `#[tokio::main]`). One worker thread per core, read from `std::thread::available_parallelism` unless `worker_threads` or the `TOKIO_WORKER_THREADS` variable says otherwise; each worker has a local run queue and steals from the others when idle (essentials describes the queues). Beside the workers is the *blocking pool*, the threads behind `spawn_blocking`, which grows on demand to 512 by default, and the I/O and timer drivers.

**Current-thread.** Everything runs on the one thread that called `block_on`: no work stealing, no parallelism, no cross-thread wake-ups. This is what `#[tokio::test]` uses unless you ask for `flavor = "multi_thread"`.

**Local** (`flavor = "local"`). Current-thread plus `spawn_local`, for tasks that are not `Send`.

`#[tokio::main]` is a macro that writes a synchronous `main` for you. Tokio's documentation for the attribute gives the expansion, "Equivalent code not using `#[tokio::main]`", which is this:

```rust
fn main() {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            println!("Hello world");
        })
}
```

`#[tokio::test]` expands the same way with `new_current_thread()` inside a `#[test]` function, plus `.start_paused(true)` when you ask for paused time. `Runtime::block_on` is the whole bridge between the synchronous and the async world: it runs one future to completion on the calling thread, driving the runtime while it waits. That is also its limit. A synchronous helper that calls it from inside async code panics at run time:

```rust
use tokio::runtime::Handle;

async fn fetch_rate() -> f64 {
    1.08 // stands in for an HTTP call
}

/// A synchronous helper deep in the call stack that needs one async value.
fn price_in_eur(usd: f64) -> f64 {
    let rate = Handle::current().block_on(fetch_rate()); // "just block on it"
    usd * rate
}

#[tokio::main]
async fn main() {
    println!("{}", price_in_eur(10.0));
}
```

```text
thread 'main' (2754223) panicked at examples/nested.rs:9:34:
Cannot start a runtime from within a runtime. This happens because a function (like `block_on`) attempted to block the current thread while the thread is being used to drive asynchronous tasks. If you are in an async function, use `.await` on the future instead of blocking on it.
```

The flavour changes one thing a Python engineer does not expect: `tokio::spawn` requires `Send` on *every* flavour, because the function cannot know which runtime it will be called on. On the current-thread runtime, an `Rc` in a spawned task is still a compile error:

```rust fails
use std::cell::RefCell;
use std::rc::Rc;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let hits = Rc::new(RefCell::new(0u64));
    let task_hits = Rc::clone(&hits);
    tokio::spawn(async move {
        tokio::task::yield_now().await;
        *task_hits.borrow_mut() += 1;
    })
    .await
    .unwrap();
    println!("hits: {}", hits.borrow());
}
```

```text
error: future cannot be sent between threads safely
   --> examples/ct_spawn.rs:8:5
    |
  8 | /     tokio::spawn(async move {
  9 | |         tokio::task::yield_now().await;
 10 | |         *task_hits.borrow_mut() += 1;
 11 | |     })
    | |______^ future created by async block is not `Send`
    |
    = help: within `{async block@examples/ct_spawn.rs:8:18: 8:28}`, the trait `Send` is not implemented for `Rc<RefCell<u64>>`
note: captured value is not `Send`
note: required by a bound in `tokio::spawn`
```

Only `spawn_local` drops the bound, which is why the local flavour exists. How to choose:

| Situation | Flavour | Why |
|---|---|---|
| A network service | Multi-thread | Uses every core; one slow task does not stall the rest |
| Tests | Current-thread (the `#[tokio::test]` default), with `start_paused` for time | Deterministic interleaving; the exercises here run this way |
| A CLI that makes a few concurrent requests | Current-thread | One thread, no synchronisation, fast start-up |
| Code built on `!Send` types (some GUI and FFI handles) | Local, with `spawn_local` | No `Send` bound |
| One runtime per core, sharing nothing (a proxy, a database) | Several current-thread runtimes, one per thread | A specialised design; measure before adopting it |

## Cooperative scheduling: a task that never awaits starves the rest

A runtime cannot interrupt a task. It regains the thread only when the task's `poll` returns, which happens at an `.await` that is not ready, or at the end. So a task that computes for 60 ms without an `.await` holds its worker for 60 ms. On the current-thread runtime that is everything; on the multi-thread runtime it is every task queued on that worker. A heartbeat ticking every 20 ms, and a report built in an `async fn` with no `.await` inside:

```rust
async fn build_report(rows: u64) -> u64 {
    (0..rows).map(score).fold(0, u64::wrapping_add) // about 60 ms of CPU, no .await
}
```

```text
   1 ms  heartbeat
  21 ms  heartbeat
  31 ms  report starts (yielding: false)
  98 ms  report done
  98 ms  heartbeat
  98 ms  heartbeat
  98 ms  heartbeat
 101 ms  heartbeat
 121 ms  heartbeat
```

The heartbeats due at 41, 61 and 81 ms all fired at 98 ms, together. In a service the heartbeat is a health check that times out, or every other request on that worker. Giving the thread back periodically fixes the symptom:

```rust
async fn build_report_yielding(rows: u64) -> u64 {
    let mut total = 0u64;
    for row in 0..rows {
        total = total.wrapping_add(score(row));
        if row % 10_000 == 0 {
            tokio::task::yield_now().await; // give the thread back every 10,000 rows
        }
    }
    total
}
```

```text
  31 ms  report starts (yielding: true)
  40 ms  heartbeat
  61 ms  heartbeat
  80 ms  heartbeat
  93 ms  report done
```

The real fix for 60 ms of CPU is to move it off the runtime (`spawn_blocking`, or rayon with a oneshot channel back), which [backpressure and blocking](/learn/rust/concurrency-and-async/backpressure-and-blocking) covers. `yield_now` is for long loops that are mostly async, where a little CPU per item adds up. Alice Ryhl, a Tokio maintainer, gives the rule of thumb in ["Async: What is blocking?"](https://ryhl.io/blog/async-what-is-blocking/) (2020): no more than 10 to 100 microseconds between `.await`s.

**Tokio's budget.** There is a subtler way to starve a runtime: a loop whose `.await`s are always ready. A channel that is already full, a socket with data waiting: each `recv().await` returns `Ready` at once, so the loop never yields. Tokio's answer, introduced in the blog post ["Reducing tail latencies with automatic cooperative task yielding"](https://tokio.rs/blog/2020-04-preemption) (2020), is a per-task budget: each time the scheduler polls a task, it gets 128 operations on Tokio resources; when the budget is spent, Tokio's resources return "not ready" until the task yields, and the budget resets. (The post says 128 "was picked mostly because it felt good", and reported tail latencies cut by almost 3x in some cases.) The `tokio::task::coop` module documents the mechanism and the opt-out, `unconstrained`. Draining 5 million values from a full channel beside a 10 ms ticker:

```rust
async fn drain(mut rx: mpsc::UnboundedReceiver<u64>) -> u64 {
    let mut total = 0u64;
    while let Some(v) = rx.recv().await {
        total = total.wrapping_add(v);
    }
    total
}
```

```text
budget on : drained in 53 ms; 10 ms ticks that ran meanwhile: 5
budget off: drained in 42 ms; 10 ms ticks that ran meanwhile: 0
```

With the budget, the drain paid about a quarter in throughput and the ticker kept its schedule; wrapped in `unconstrained`, the drain was faster and the ticker did not run at all. The budget only counts operations on Tokio's own resources. It does nothing for the report above, which never touches one: pure CPU is invisible to it.

## What a task costs

A spawned task is one heap allocation holding the future's state machine plus Tokio's header. The Tokio tutorial's "Spawning" chapter says tasks "require only a single allocation and 64 bytes of memory"; that is the overhead, and the future comes on top. Measured with a counting allocator and 100,000 tasks parked on a semaphore (Tokio 1.54.2, release build):

| | Memory | Create |
|---|---|---|
| Tokio task, minimal future (112-byte state machine) | 256 bytes of heap | 180 to 310 ns per `spawn` |
| Tokio task holding a 1 KiB buffer across its `.await` | 1,280 bytes | 540 to 780 ns |
| Spawn and await an empty task from inside a task | | 190 ns (current-thread), 460 to 530 ns (multi-thread, 4 workers) |
| Goroutine ([Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials)) | 2.0 KiB of stack in use, 2.8 KiB from the OS | about 1.4 µs including first scheduling |
| OS thread ([fearless concurrency](/learn/rust/concurrency-and-async/fearless-concurrency-for-real)) | 2 MiB of stack reserved (the `std::thread` default) | about 100 µs to spawn and join |

A parked task is an eighth to a tenth of a goroutine because it has no stack: its state is exactly the locals alive across its `.await`s, which also means a large local held across an `.await` is paid per task, as the 1 KiB row shows. That is the essentials lesson's future-size measurement, multiplied by the number of connections. One more number puts the multi-thread runtime in context: spawning and awaiting from *outside* the runtime (from `block_on`'s thread, so every round trip wakes a sleeping worker) took 76 to 80 µs here. Cross-thread wake-ups are the expensive part of concurrency on this machine, which is also why the previous lesson's rayon call had a 60 µs floor.

## asyncio, goroutines and Rust async compared

| | asyncio | Goroutines | Rust async (Tokio) |
|---|---|---|---|
| Unit | Coroutine, wrapped in a task | Goroutine with its own growable stack (stackful) | Future, a state machine with no stack (stackless), wrapped in a task |
| Runtime | One event loop per thread, in the standard library | Built into every Go program, one per process | A library you choose and start; none in the language |
| Parallelism | None for Python code (the GIL); one loop runs one coroutine at a time | Across all cores, `GOMAXPROCS` threads | Across all cores on the multi-thread runtime; none on current-thread |
| Where a task can be suspended | Only at `await` | Anywhere: at blocking calls, and the scheduler preempts long-running goroutines | Only at `.await` |
| A blocking call (`time.sleep`, a synchronous driver) | Stalls the whole loop | Fine: the runtime parks the goroutine and hands the thread on | Stalls a worker and every task queued on it |
| Cancellation | `task.cancel()` raises `CancelledError` at the next `await`; the code can catch it | None from outside: cooperative, through `context.Context` ([goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes)) | Drop the future: it stops at its current `.await` and its destructors run; the code cannot intercept it |
| Function colouring | Yes: `async def` and `await` | No: every function can block | Yes: `async fn` and `.await` |

The rows hang together. Go can make every call look synchronous because each goroutine has its own stack, which the runtime can park at any point and grow by copying (possible because its garbage collector knows where every pointer is). Rust and Python mark suspension points explicitly, which is what lets a future be a plain value with no stack, and what lets Rust cancel by dropping. The cost of that design is the last row.

## Function colouring, honestly

Bob Nystrom's essay ["What Color is Your Function?"](https://journal.stuffwithstuff.com/2015/02/01/what-color-is-your-function/) (2015) named the problem: in a language with async functions, they can be called only from other async functions, calling them takes different syntax, and some core library functions come only in that colour, so the colour spreads. He named Go as a language that avoids it, through goroutines.

Rust has all of it. An `async fn` can only be awaited from async code; synchronous code needs a runtime and `block_on`, and if that synchronous code is itself running inside a runtime, it panics, as shown above. Libraries ship twice or pick a side (`reqwest` has a separate `blocking` client), traits need `async fn` support and `Send` bounds of their own (the lesson on [async traits and lifetimes](/learn/rust/concurrency-and-async/async-traits-and-lifetimes)), and closures and iterators have async twins. A second split runs inside the async colour: a library built on one runtime's I/O types does not run on another.

Why the community accepts it: Without Boats, who led the design of `async`/`await`, sets out the argument in ["Why async Rust?"](https://without.boats/blog/why-async-rust/) (2023). Rust had green threads before 1.0 and removed them: a language without a garbage collector cannot copy stacks the way Go does, segmented stacks had unpredictable costs, and a built-in runtime made calls into C expensive and ruled out embedded targets. Stackless futures compile to state machines with no runtime cost, work with ownership and borrowing, and run anywhere from a microcontroller to a server. The essay concedes that stackful designs avoid colouring; the colour is the price of that design. In daily use the colour also carries information, the way `?` does for errors: every `.await` marks a point where the task may be suspended, which is where it may be cancelled and where shared state may change. Go's uniformity hides exactly those points.

What it costs you in practice is small if you follow one rule: keep functions synchronous unless they wait. Parsing, validation, formatting and pricing logic are ordinary functions called from async code; only the functions that do I/O, or call something that does, are `async`. Clippy's `unused_async` (pedantic) finds the `async fn`s that never await, and the second exercise uses it.

## The ecosystem: Tokio, and what happened to the alternatives

Tokio is the default: axum, hyper's server and client utilities, tonic, `reqwest`, `sqlx` and the AWS SDK all run on it. The other names you will meet:

- **async-std** has been discontinued. Its documentation now opens with "`async-std` has been discontinued; use `smol` instead", and the crate is marked deprecated in favour of smol (version 1.13.2). Tutorials that use it are out of date.
- **smol** is a small runtime, and the one async-std's notice recommends.
- **Runtime-agnostic libraries** depend on traits rather than on a runtime. The `futures` crate's combinators (`join_all`, `FuturesUnordered`, stream adapters) work on any executor, and hyper 1.x defines its own `rt` traits ("traits and types that allow hyper to be runtime-agnostic") for executors, timers and I/O.

In practice, a service picks Tokio and stops thinking about it, and a library that does I/O either picks Tokio too or takes the I/O traits as parameters.

## When not to use async

Async pays when one process waits on many things at once: thousands of connections, fan-out to many backends, long-polling clients. It does not make CPU-bound code faster, and it charges colouring, `Send` bounds and a runtime for the privilege.

- **CPU-bound work** (image processing, a compiler, a batch job): threads and rayon, from the previous lesson. Async adds nothing but overhead.
- **A CLI or a script** that makes a handful of calls: synchronous code, or a current-thread runtime around the two calls that benefit from overlap.
- **A low-concurrency internal tool**: a hundred threads cost about 200 MiB of reserved (mostly untouched) stack and a few milliseconds to start. A thread per request is fine at that scale, and the code is simpler.
- **A library that does not do I/O**: never async. Let callers decide.

The threshold is concurrency, not "it talks to the network". A service holding 100,000 mostly idle connections needs async (at 256 bytes a task); one making 20 calls a second does not.

## What the community settled on, and where it still argues

Settled: Tokio as the default runtime; the multi-thread flavour for services and current-thread for tests; frequent `.await`s and blocking work off the workers (Ryhl's post and Tokio's own documentation); `join!` for fixed fan-out inside a request; synchronous by default for code that does not wait. The Tokio tutorial teaches this shape.

Still argued:

- **Whether async Rust is worth its complexity** for ordinary services. Critics point at the colouring, the `Send + 'static` bounds and `Pin`; defenders point at the memory per connection and at Without Boats' argument that nothing else fits Rust's constraints. Both are right about the facts; the disagreement is about how many services need 100,000 concurrent connections.
- **Work-stealing versus thread-per-core.** Tokio's multi-thread runtime moves tasks between threads, which forces `Send` on everything; thread-per-core designs pin each task to one core, drop the `Send` bound and avoid cross-thread wake-ups, at the cost of imbalance when one core's tasks are heavier.

This course's position: write services on Tokio's multi-thread runtime, keep the async colour to the I/O layer, and use the current-thread runtime in tests. Treat thread-per-core as a specialised design you adopt after measuring a problem it solves.

## When to break the rule

- **`spawn` instead of `join!`** when the work must outlive the request (persisting a reply after the client disconnects) or should run on another core. Then own the task, as the next lesson shows.
- **A `block_on` in synchronous code** at the edge of the program: `main`, a test, a synchronous callback from a C library on a thread the runtime does not own. Never inside async code.
- **A long synchronous stretch inside a task** when it is bounded and measured: a 50 µs parse is fine; a 50 ms one is not.
- **`unconstrained`** for a loop whose throughput matters more than its neighbours' latency, on a runtime where you have measured both.

## How it fails in production

**A side effect silently never happens.** Symptom: an audit row, a cache invalidation or a metric is missing for some code path; no error anywhere. Diagnosis: an `async fn` called without `.await` (the compiler warned; the warning scrolled past) or bound with `let _ =`. Fix: `-D warnings` in CI, so `unused_must_use` and `let_underscore_future` fail the build.

**Latency for every endpoint rises together, health checks included.** Symptom: p99 climbs across unrelated routes while CPU is high on a few workers. Diagnosis: a handler does CPU work or a blocking call (`std::thread::sleep`, a synchronous driver, `std::fs` on a slow disk) between `.await`s; `tokio-console` or a span around the handler shows long polls, and a profile shows the hot function on a `tokio-runtime-worker` thread. Fix: `spawn_blocking` or rayon for the work, `tokio::time::sleep` and async I/O for the waiting.

**A service panics at start-up, or in one code path, with "Cannot start a runtime from within a runtime".** Diagnosis: a synchronous wrapper around async code (often in a library, or a `Drop` impl) calls `block_on` from inside a task. Fix: make the caller async and `.await`, or move the call to a context the runtime does not own; `tokio::task::block_in_place` exists for the multi-thread runtime, but it is a last resort.

**A test passes, production deadlocks or races.** Diagnosis: the test ran on the current-thread runtime, where tasks interleave only at `.await`s, and production's multi-thread runtime runs them in parallel; or the reverse, code that relies on `block_in_place`, which panics on current-thread. Fix: run the concurrency tests that matter under `#[tokio::test(flavor = "multi_thread")]` as well.

## What a reviewer flags

- **A future created into a variable "to start it", awaited later.** It starts at the `.await`. Use `join!`, or `spawn` if it must run independently.
- **`async fn` with no `.await` inside.** Make it synchronous; clippy's `unused_async` finds them.
- **`let _ = some_async_call();`.** It does nothing; `let_underscore_future` flags it.
- **`std::thread::sleep`, `std::fs`, a blocking client or a long computation in an `async fn`.** `tokio::time::sleep`, Tokio's async I/O, or `spawn_blocking`.
- **`Handle::current().block_on` or a new `Runtime` inside library code.** Return a future and let the caller await it.
- **`tokio::spawn` for work the request needs before it can answer.** `join!` keeps it tied to the request and lets it borrow.
- **A `RefCell` borrow or a `std` mutex guard alive across an `.await`.** Scope it to end before the `.await`.

## Exercises

Both exercises run on Tokio's current-thread runtime with paused time, so a 100 ms call takes no real time and the tests can assert exactly how long your code waited.

```exercise
id: join-what-is-independent
title: "Fix it: a dashboard that waits for its calls one after another"
prompt: |
  `dashboard` makes three calls: the profile (100 ms), the order history (150 ms) and the offers
  for the user's tier (30 ms). The comments say the first two are "started" at the top. They are
  not: a future does nothing until it is awaited, so the calls run one after another and a healthy
  dashboard takes 280 ms.

  Make the dashboard ready as soon as its slowest independent chain allows. The offers need the
  profile's tier, so they must come after it; nothing else depends on anything. A healthy
  dashboard should take 150 ms, an orders outage should be reported when the orders call fails
  (150 ms), and a missing user should be reported as soon as the profile call says so (100 ms),
  without waiting for the orders.

  Done when the tests pass.
languages: [rust]
starter:
  rust: |
    use std::time::Duration;
    use tokio::time::sleep;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Tier {
        Free,
        Pro,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Profile {
        pub user_id: u64,
        pub tier: Tier,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Dashboard {
        pub profile: Profile,
        pub orders: Vec<u64>,
        pub offers: Vec<String>,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum FetchError {
        NoSuchUser(u64),
        OrdersUnavailable,
    }

    /// The profile service answers in 100 ms. User 0 does not exist.
    pub async fn fetch_profile(user_id: u64) -> Result<Profile, FetchError> {
        sleep(Duration::from_millis(100)).await;
        if user_id == 0 {
            return Err(FetchError::NoSuchUser(user_id));
        }
        let tier = if user_id.is_multiple_of(2) {
            Tier::Pro
        } else {
            Tier::Free
        };
        Ok(Profile { user_id, tier })
    }

    /// The order history takes 150 ms. It is down for user 13.
    pub async fn fetch_orders(user_id: u64) -> Result<Vec<u64>, FetchError> {
        sleep(Duration::from_millis(150)).await;
        if user_id == 13 {
            return Err(FetchError::OrdersUnavailable);
        }
        Ok(vec![user_id * 100 + 1, user_id * 100 + 2])
    }

    /// The offers service takes 30 ms and needs the user's tier.
    pub async fn fetch_offers(tier: Tier) -> Vec<String> {
        sleep(Duration::from_millis(30)).await;
        match tier {
            Tier::Free => vec!["upgrade-to-pro".to_string()],
            Tier::Pro => vec!["annual-discount".to_string()],
        }
    }

    pub async fn dashboard(user_id: u64) -> Result<Dashboard, FetchError> {
        let profile = fetch_profile(user_id); // start the profile fetch
        let orders = fetch_orders(user_id); // start the orders fetch
        let profile = profile.await?;
        let offers = fetch_offers(profile.tier).await;
        let orders = orders.await?;
        Ok(Dashboard {
            profile,
            orders,
            offers,
        })
    }
test_file:
  rust: |
    use exercise::*;
    use std::time::Duration;
    use tokio::time::Instant;

    // Time is paused: the services' sleeps take no real time, and
    // `Instant::elapsed` reports exactly how long the dashboard waited.

    #[tokio::test(start_paused = true)]
    async fn builds_the_dashboard() {
        let got = dashboard(2).await;
        assert_eq!(
            got,
            Ok(Dashboard {
                profile: Profile {
                    user_id: 2,
                    tier: Tier::Pro
                },
                orders: vec![201, 202],
                offers: vec!["annual-discount".to_string()],
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn offers_match_the_users_tier() {
        let got = dashboard(3).await.expect("user 3 exists");
        assert_eq!(got.offers, vec!["upgrade-to-pro".to_string()]);
    }

    #[tokio::test(start_paused = true)]
    async fn is_ready_when_the_slowest_independent_call_is() {
        let start = Instant::now();
        dashboard(2).await.expect("user 2 exists");
        assert_eq!(
            start.elapsed(),
            Duration::from_millis(150),
            "orders take 150 ms; profile then offers take 130 ms beside them"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_missing_user_is_reported_without_waiting_for_orders() {
        let start = Instant::now();
        assert_eq!(dashboard(0).await, Err(FetchError::NoSuchUser(0)));
        assert_eq!(
            start.elapsed(),
            Duration::from_millis(100),
            "the profile fails at 100 ms; nothing else is worth waiting for"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_orders_outage_is_reported() {
        let start = Instant::now();
        assert_eq!(dashboard(13).await, Err(FetchError::OrdersUnavailable));
        assert_eq!(
            start.elapsed(),
            Duration::from_millis(150),
            "the orders call fails at 150 ms"
        );
    }
hints:
  - "Draw the dependencies: profile, then offers; orders on its own. The total is the longer of the two chains, 130 ms or 150 ms."
  - "An `async { ... }` block is a future too. Put the profile and the offers in one block, with `?` inside it, and run that block beside the orders call."
  - "`tokio::try_join!` polls its futures together and returns the first error as soon as it happens, dropping the others."
time_limit_ms: 3000
```

```exercise
id: colour-only-what-waits
title: "Make it idiomatic: async only where the code waits"
prompt: |
  `checkout` prices a cart. Only one thing in it waits: the price lookup, which is a network call.
  The first-month port made every helper `async` anyway, so parsing a line, applying a discount and
  formatting a price all need `.await` and can only be called from async code. Every test passes.

  Make each function async only if it waits on something. The reviewer's checks are clippy's
  `unused_async` lint and no fake waiting to satisfy it: no `yield_now`, no `ready(...)`, no
  empty `async {}` block. The public API, `PriceService::price_of` and `checkout`, stays async.

  Done when the tests still pass and clippy is quiet with `unused_async` added.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;
    use std::time::Duration;

    #[derive(Debug, PartialEq, Eq)]
    pub enum CheckoutError {
        BadLine(String),
        UnknownSku(String),
    }

    /// The price service. Looking a price up is a network call (20 ms).
    pub struct PriceService {
        prices: HashMap<String, u64>,
    }

    impl PriceService {
        pub fn new(prices: &[(&str, u64)]) -> Self {
            PriceService {
                prices: prices.iter().map(|(s, p)| (s.to_string(), *p)).collect(),
            }
        }

        pub async fn price_of(&self, sku: &str) -> Option<u64> {
            tokio::time::sleep(Duration::from_millis(20)).await;
            self.prices.get(sku).copied()
        }
    }

    /// Parses one cart line, `"<sku> x<quantity>"`.
    async fn parse_line(line: &str) -> Result<(String, u64), CheckoutError> {
        let bad = || CheckoutError::BadLine(line.to_string());
        let (sku, quantity) = line.split_once(" x").ok_or_else(bad)?;
        let quantity = quantity.parse().map_err(|_| bad())?;
        Ok((sku.to_string(), quantity))
    }

    /// Prices one line by asking the price service.
    async fn line_total(prices: &PriceService, sku: &str, quantity: u64) -> Result<u64, CheckoutError> {
        let unit = prices
            .price_of(sku)
            .await
            .ok_or_else(|| CheckoutError::UnknownSku(sku.to_string()))?;
        Ok(unit * quantity)
    }

    /// 10% off orders of 10,000 cents or more.
    async fn apply_discount(subtotal: u64) -> u64 {
        if subtotal >= 10_000 {
            subtotal - subtotal / 10
        } else {
            subtotal
        }
    }

    /// Formats cents as a price, `"123.45"`.
    async fn format_cents(cents: u64) -> String {
        format!("{}.{:02}", cents / 100, cents % 100)
    }

    /// Prices a cart and returns the total to charge, formatted.
    pub async fn checkout(prices: &PriceService, cart: &[&str]) -> Result<String, CheckoutError> {
        let mut subtotal = 0;
        for line in cart {
            let (sku, quantity) = parse_line(line).await?;
            subtotal += line_total(prices, &sku, quantity).await?;
        }
        let total = apply_discount(subtotal).await;
        Ok(format_cents(total).await)
    }
test_file:
  rust: |
    use exercise::*;
    use std::time::Duration;
    use tokio::time::Instant;

    fn prices() -> PriceService {
        PriceService::new(&[("mug", 1_250), ("lamp", 4_999)])
    }

    #[tokio::test(start_paused = true)]
    async fn totals_a_cart() {
        let got = checkout(&prices(), &["mug x2", "lamp x1"]).await;
        assert_eq!(got, Ok("74.99".to_string()));
    }

    #[tokio::test(start_paused = true)]
    async fn large_orders_get_ten_percent_off() {
        let got = checkout(&prices(), &["lamp x3"]).await;
        assert_eq!(
            got,
            Ok("134.98".to_string()),
            "14,997 cents minus 1,499 (10%, rounded down)"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_malformed_line_is_reported() {
        let got = checkout(&prices(), &["mug two"]).await;
        assert_eq!(got, Err(CheckoutError::BadLine("mug two".to_string())));
    }

    #[tokio::test(start_paused = true)]
    async fn an_unknown_sku_is_reported() {
        let got = checkout(&prices(), &["hat x1"]).await;
        assert_eq!(got, Err(CheckoutError::UnknownSku("hat".to_string())));
    }

    #[tokio::test(start_paused = true)]
    async fn only_the_price_lookups_take_time() {
        let start = Instant::now();
        checkout(&prices(), &["mug x1", "lamp x1"])
            .await
            .expect("both skus exist");
        assert_eq!(
            start.elapsed(),
            Duration::from_millis(40),
            "two 20 ms price lookups, one after the other"
        );
    }
lints: [clippy::unused_async]
forbid:
  - pattern: 'yield_now'
    message: "Yielding to make a function look asynchronous keeps the colour and adds a trip through the scheduler. Make the function synchronous."
  - pattern: '\bready\s*\('
    message: "Awaiting a ready future only silences the lint. Make the function synchronous."
  - pattern: 'async\s*(?:move\s*)?\{\s*\}'
    message: "Awaiting an empty async block only silences the lint. Make the function synchronous."
hints:
  - "Which helpers contain an `.await` on something that really waits? Only those stay `async`."
  - "Dropping `async` from a function also removes the `.await` from each call to it."
time_limit_ms: 3000
```

## Senior signals

- You read `let f = fetch();` as "a value was built, nothing ran", and know that JavaScript promises start eagerly while Rust futures and Python coroutines do not.
- You treat every `.await` as a point where the world may change and the stretch between two as one that holds its thread, and you size that stretch (10 to 100 µs).
- You choose `join!` for work a request needs and `spawn` for work with its own lifetime, and can list what `spawn` adds: `Send + 'static`, an allocation, a detached lifetime, caught panics.
- You can say what `#[tokio::main]` and `#[tokio::test]` expand to, which flavour each uses, and why `tokio::spawn` needs `Send` even on current-thread.
- You know Tokio's budget (128 operations per poll, on Tokio resources only) and what it cannot rescue: CPU work that never touches a resource.
- You can quantify a task (a few hundred bytes plus whatever it holds across `.await`) against a goroutine (about 2 KiB) and a thread (2 MiB reserved, about 100 µs to start).
- You can argue function colouring both ways and keep the colour to the code that waits.

## Check yourself

```quiz
- q: |-
    `fetch` sleeps for 100 ms and returns its argument. On Tokio, how long does `both` take?

    ```rust
    use std::time::Duration;

    async fn fetch(x: u32) -> u32 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        x
    }

    pub async fn both() -> u32 {
        let a = fetch(1);
        let b = fetch(2);
        a.await + b.await
    }
    ```
  options: ["About 200 ms: each future starts only when it is awaited", "It does not compile: a future must be awaited where it is created", "About 100 ms: the multi-thread runtime runs them in parallel", "About 100 ms: both futures started when they were created"]
  answer: 0
  explanation: >-
    Calling an async fn only builds its state machine; it runs when polled, and here the first poll of b happens after a has finished. Creating both first changes nothing, and the runtime flavour does not matter because neither future was spawned. tokio::join!(fetch(1), fetch(2)) polls both together and takes about 100 ms. Storing a future and awaiting it later compiles fine, which is why this shape survives review.
- q: |-
    What does this program print?

    ```rust
    async fn audit(event: &str) {
        println!("audit: {event}");
    }

    #[tokio::main]
    async fn main() {
        let _ = audit("login");
        println!("done");
    }
    ```
  options: ["`audit: login`, then `done`", "`done`, then `audit: login` when the runtime shuts down", "`done` only; `audit` never runs", "Nothing: it fails to compile on an unused future"]
  answer: 2
  explanation: >-
    let _ = binds nothing and drops the future at once, unpolled, so its body never runs. It compiles: rustc's unused_must_use warning does not fire for let _, but clippy's let_underscore_future (on by default) reports a non-binding let on a future. A runtime never polls a future it was not given; only spawned tasks or awaited futures run, and they do not run at shutdown.
- q: >-
    A handler on Tokio's multi-thread runtime hashes a 5 MB upload with a synchronous SHA-256 function, about 15 ms of CPU, between two awaits. What does a reviewer expect to see under load?
  options: ["Higher latency for tasks queued on the same worker while it hashes", "A panic, because blocking calls are forbidden inside async functions", "Only this request is slower; other tasks move to idle workers at once", "Nothing: Tokio preempts tasks that run longer than their budget"]
  answer: 0
  explanation: >-
    Scheduling is cooperative: the worker is held until the task reaches an await that is not ready. Tokio's budget counts operations on Tokio resources and cannot interrupt pure CPU work. Idle workers can steal tasks waiting in the busy worker's queue, which softens the effect, but under load there are no idle workers, and every hash adds 15 ms to whatever was queued behind it. Nothing panics. The fix is spawn_blocking or rayon with a oneshot back.
- q: |-
    Reviewing this function, which change do you ask for?

    ```rust
    pub async fn total_cents(lines: &[(u64, u64)]) -> u64 {
        lines.iter().map(|(unit, qty)| unit * qty).sum()
    }
    ```
  options: ["Move the loop into `spawn_blocking`, since loops block the runtime", "Remove `async`: nothing in it waits, and it forces callers to be async", "Make it take `Vec<(u64, u64)>` so the future is `'static`", "Add a `yield_now().await` so the function gives other tasks a turn"]
  answer: 1
  explanation: >-
    An async fn with no await is ordinary code wearing the async colour: every caller must be async and must await it, and it gains nothing. Clippy's unused_async (pedantic) reports it. A short sum is microseconds of work, far below the point where yielding or spawn_blocking pays, and nothing here is spawned, so 'static is irrelevant.
- q: >-
    You `tokio::spawn` a future that holds an `Rc` across an `.await`, inside `#[tokio::main(flavor = "current_thread")]`. What happens?
  options: ["It compiles: on a single thread, Send is not required", "It compiles, then panics when the task is polled on another thread", "It fails to compile: `tokio::spawn` requires `Send` on every flavour", "It compiles, but the Rc is cloned into an Arc automatically"]
  answer: 2
  explanation: >-
    tokio::spawn's signature requires F: Future + Send + 'static whatever runtime it is called on, and the compiler reports that the future cannot be sent between threads safely because Rc is not Send. Tasks that are not Send need spawn_local, on a LocalSet or a runtime built with flavor = "local". Rust never converts Rc to Arc for you.
```
