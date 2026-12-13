---
slug: backpressure-and-blocking
title: "Backpressure and blocking: what keeps an async service alive under load"
description: Design backpressure into a Tokio service with bounded channels, load shedding, semaphores and buffered streams, keep blocking and CPU-bound work off the runtime with spawn_blocking and rayon, and know what each choice does under overload, with queue growth, runtime stalls and tail latency measured.
minutes: 55
difficulty: hard
tags: [rust, async, tokio, backpressure, semaphore, streams, spawn-blocking, languages]
---
A Python service accepts events over HTTP, answers 202 at once, and lets a background worker fan each event out to the user's followers:

```python
queue: asyncio.Queue[Event] = asyncio.Queue()  # maxsize=0: no limit


@app.post("/events", status_code=202)
async def ingest(event: Event) -> None:
    queue.put_nowait(event)


async def worker() -> None:
    while True:
        event = await queue.get()
        followers = await load_followers(event.user_id)
        await asyncio.gather(*(push(f, event.kind) for f in followers))
```

The Rust port is line for line. Tokio even has the same unbounded queue:

```rust
/// `POST /events`: accept now, process later.
async fn ingest(
    State(queue): State<mpsc::UnboundedSender<Event>>,
    Json(event): Json<Event>,
) -> StatusCode {
    let _ = queue.send(event);
    StatusCode::ACCEPTED
}

/// The worker: one event at a time, each a few database writes.
async fn process_events(mut queue: mpsc::UnboundedReceiver<Event>) {
    while let Some(event) = queue.recv().await {
        let followers = load_followers(event.user_id).await;
        notify_all(&followers, &event).await;
    }
}

/// Tell every follower, all at once.
async fn notify_all(followers: &[u64], event: &Event) {
    join_all(followers.iter().map(|&f| push_notification(f, &event.kind))).await;
}
```

It works in every test. Under load it fails in the two ways this lesson is about. To see the first, let a producer outrun its consumer: 100,000 events of 1 KiB each, a consumer that needs 10 µs per event, the producer as fast as it can go, on a two-worker runtime (rustc 1.98.1 `--release`, Tokio 1.54.2, on the course's Ryzen 9 9950X3D under WSL2, each mode in its own process; one of three runs shown, and across the runs the unbounded p50 ranged from 561 to 622 ms and the bounded p99 from 12 to 17 ms):

| Channel | Most events queued | Time from send to processing, p50 | p99 | Peak RSS | Total time |
|---|---|---|---|---|---|
| `unbounded_channel` | 79,000 | 603 ms | 826 ms | 86.8 MiB | 1.41 s |
| `channel(1024)` | 1,024 | 11.2 ms | 11.8 ms | 6.4 MiB | 1.10 s |

The consumer is the bottleneck in both rows, so both finish in about the same time: an unbounded queue made nothing faster. It moved the waiting into memory (80 MB for 80,000 events of 1 KiB) and into latency (each event waited behind everything queued before it). A reviewer's comments:

1. **An unbounded queue converts overload into memory growth and latency, and hides both until the process is killed.** In production the producer is the internet, and nothing ever tells it to slow down. When the pod is OOM-killed, every event that was answered with 202 is lost.
2. **The 202 is a promise the service cannot keep.** A queue with a bound could answer 503 when full, and the client would retry later; this one says yes to everything.
3. **`join_all` over the followers is an unbounded fan-out.** A user with 400,000 followers opens 400,000 requests to the push provider at once, from one task. The provider rate-limits you, sockets run out, and every other event waits behind that one.

The second failure is blocking: code that never yields, so that one slow call stalls every task on its thread. Both have the same cure, which is to decide in advance how much work the service will hold, and what happens to the rest. [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) showed the two tools this repository already uses (a bounded `mpsc` channel for the coach stream and a semaphore around `spawn_blocking` for password hashing); this lesson is about choosing them.

## Backpressure is a property you design

Backpressure is a slow consumer slowing its producer down, all the way back to the source. It exists only where every queue on the path has a bound. Tokio's `sync` module documentation says it of `mpsc`'s capacity: setting it properly is key to a robust program.

A bounded `mpsc::channel(n)` gives the producer three ways to send, and the choice is a decision about who waits:

| Call | When the channel is full | Use it when |
|---|---|---|
| `send(v).await` | The producer's task waits until there is room | The producer can afford to wait, and waiting should propagate upstream (a stream pump, a pipeline stage) |
| `try_send(v)` | Returns `TrySendError::Full(v)` at once; you decide | The producer must not wait: an HTTP handler, a metrics call on a hot path |
| `send_timeout(v, d).await` | Waits up to `d`, then returns the value | You can wait a little, never long |

`send().await` is backpressure in its purest form: the coach route's pump stops reading from the model API while the browser is slow, and the slowdown reaches the model connection instead of memory. But a handler that awaits a full queue holds a connection, a request body and its slot in your server's concurrency budget while it waits, which is just a queue with another name. At the edge of the system, where the producer is a client, the honest answer is to refuse:

```rust
/// Accepts an event for asynchronous processing, or says "not now".
async fn ingest(State(queue): State<mpsc::Sender<Event>>, Json(event): Json<Event>) -> Response {
    match queue.try_send(event) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(TrySendError::Full(_)) => {
            let mut res = StatusCode::SERVICE_UNAVAILABLE.into_response();
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            res
        }
        // The worker has stopped: we are shutting down.
        Err(TrySendError::Closed(_)) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}
```

With a capacity of 2 and three events in a row:

```text
event 1: 202 Accepted None
event 2: 202 Accepted None
event 3: 503 Service Unavailable Some("1")
```

That is load shedding: when the service is over capacity, it says so quickly and cheaply, and the client's retry with backoff spreads the load out. What "shedding" means depends on the caller. For an HTTP client it is a 503 with `Retry-After`, the status [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary) reserves for "try the same request later". For a metrics or tracing pipeline it is a dropped data point and a counter of how many were dropped, because a request must never wait for its own telemetry. For a job queue backed by a database it is "leave it in the table": the database is the queue, and the channel is only the in-memory window onto it.

### Choosing a capacity

A capacity is a latency budget. By Little's law, the time an item waits in a full queue is its length divided by the rate the consumer drains it. The bounded run above is the check: 1,024 events at 10 µs each is about 10 ms, and the measured p50 was 11 ms. So pick the capacity from the delay you can tolerate: a consumer doing 2,000 jobs a second and a client willing to wait 500 ms gives 1,000. Beyond that, a bigger buffer does not add throughput; it adds latency and memory and delays the moment the system admits it is overloaded. A small buffer smooths bursts; the consumer's speed, not the buffer, decides throughput.

## Limiting concurrency with a semaphore

A bounded channel limits *queued* work; a semaphore limits *running* work. `tokio::sync::Semaphore` hands out a fixed number of permits; `acquire().await` waits for one, and dropping the permit gives it back. Permits are handed out in the order they were requested.

The standard "at most N in flight" shape takes the permit *before* spawning, so the loop that creates the work is throttled too, and moves an owned permit into the task:

```rust
/// At most `limit` fetches in flight; results in input order.
async fn fetch_all(ids: Vec<u32>, limit: usize, probe: Arc<Probe>) -> Vec<u32> {
    let n = ids.len();
    let permits = Arc::new(Semaphore::new(limit));
    let mut tasks = JoinSet::new();
    for (index, id) in ids.into_iter().enumerate() {
        // Wait for a permit *before* spawning: the loop itself is throttled,
        // so at most `limit` tasks are running at any moment.
        let permit = Arc::clone(&permits)
            .acquire_owned()
            .await
            .expect("the semaphore is never closed");
        let probe = Arc::clone(&probe);
        tasks.spawn(async move {
            let result = fetch(probe, id).await;
            drop(permit); // released when the task ends, even if it panics
            (index, result)
        });
    }
    let mut results = vec![0; n];
    while let Some(joined) = tasks.join_next().await {
        let (index, value) = joined.expect("fetch does not panic");
        results[index] = value;
    }
    results
}
```

Twelve fetches of 10 to 30 ms each, a limit of 4, on paused Tokio time (so the numbers are exact):

```text
results: [0, 100, 200, 300, 400, 500, 600, 700, 800, 900, 1000, 1100]
most in flight: 4, took 70ms
```

The details that make this the idiom:

- **`acquire_owned` on an `Arc<Semaphore>`.** A borrowed `SemaphorePermit<'_>` cannot move into a `'static` task; the semaphore docs say permits must be acquired with `acquire_owned` to cross the task boundary. The [async traits and lifetimes](/learn/rust/concurrency-and-async/async-traits-and-lifetimes) lesson explains why spawned tasks need `'static`.
- **Acquire outside, release inside.** Acquiring inside the task would spawn all twelve at once, each waiting for a permit: the limit on running work holds, but the tasks, their captured data and their memory are unbounded again.
- **The permit is a value.** It is returned by its destructor, so an early `return`, a `?` or a panic inside the task cannot leak it. [Cancellation and structured concurrency](/learn/rust/concurrency-and-async/tasks-cancellation-and-structured-concurrency) covers the `JoinSet` around it.
- **Finished tasks wait in the `JoinSet` until joined.** For a long input, reap as you go with `try_join_next` inside the loop, or the set holds every result until the end.

Two more operations matter in services. `acquire_many(k)` takes several permits at once, which turns a semaphore into a budget for something other than a count of tasks: give a 64 MiB semaphore one permit per MiB, and a 4 MiB upload takes four. The docs warn of the price: a large request at the head of the queue blocks smaller ones behind it, even when enough permits are free for them. And `close()` makes every pending and future `acquire` return an error, which is a clean way to stop admitting work at shutdown.

At the HTTP layer, the same three ideas come prepackaged as tower middleware: `ConcurrencyLimitLayer` (a semaphore in front of the service), `LoadShedLayer` (reject instead of waiting when the inner service is not ready) and `TimeoutLayer`. The services module covers tower; the mechanism inside each is what this section built by hand.

## Streams: `buffered`, `buffer_unordered`, and a hazard

For "map an async function over a list with at most N in flight", `futures::StreamExt` already has the loop above, without spawning:

```rust
async fn fetch(id: u64) -> u64 {
    // Item 0 is slow; the others are quick.
    let ms = if id == 0 { 50 } else { 10 };
    tokio::time::sleep(Duration::from_millis(ms)).await;
    id
}

#[tokio::main(flavor = "current_thread", start_paused = true)]
async fn main() {
    let start = Instant::now();
    let in_order: Vec<u64> = stream::iter(0..6).map(fetch).buffered(3).collect().await;
    println!("buffered(3):           {in_order:?} in {:?}", start.elapsed());

    let start = Instant::now();
    let as_ready: Vec<u64> = stream::iter(0..6)
        .map(fetch)
        .buffer_unordered(3)
        .collect()
        .await;
    println!("buffer_unordered(3):   {as_ready:?} in {:?}", start.elapsed());
}
```

```text
buffered(3):           [0, 1, 2, 3, 4, 5] in 60ms
buffer_unordered(3):   [1, 2, 3, 4, 5, 0] in 50ms
```

Trace the first line. `buffered(3)` starts items 0, 1 and 2. At 10 ms, 1 and 2 are done, but `buffered` yields in input order, so their outputs wait behind item 0 and still count against the three slots: nothing new starts. At 50 ms item 0 finishes, all three are yielded, and 3, 4 and 5 start, finishing at 60 ms. `buffer_unordered` yields 1 and 2 as soon as they finish and starts 3 and 4 in their place, so the slow item no longer holds the queue back. Use `buffered` when order matters and items take similar time; `buffer_unordered` (carrying an index when you need to restore order) when they vary. `for_each_concurrent(n, f)` is the same limit for side effects with no results to collect.

The hazard. Futures inside a buffered stream are not tasks. They make progress only while something polls the stream, and a `while let Some(x) = stream.next().await { … }` loop polls it only between iterations. If the loop body awaits something slow, every future in the buffer is frozen, including ones holding resources:

```rust
    let mut rows = stream::iter(0..3)
        .map(|id| {
            let pool = Arc::clone(&pool);
            async move {
                let conn = pool.acquire().await.expect("pool open");
                tokio::time::sleep(Duration::from_millis(10)).await; // the query
                println!("{:>3} ms  query {id} done, returning its connection", ms());
                drop(conn);
                id
            }
        })
        .buffered(3);
```

```rust
    while let Some(id) = rows.next().await {
        println!("{:>3} ms  processing row {id}", ms());
        tokio::time::sleep(Duration::from_millis(100)).await; // e.g. a call to another service
    }
```

With a pool of two connections and a separate health check that asks for one at 15 ms:

```text
 10 ms  query 0 done, returning its connection
 10 ms  processing row 0
110 ms  query 1 done, returning its connection
110 ms  processing row 1
110 ms  health check got a connection
220 ms  query 2 done, returning its connection
220 ms  processing row 2
```

Query 1's database work finished at 10 ms, but the code after its `.await` could not run until the loop came back for row 1, so it held its connection for an extra 100 ms. Query 2 had been handed the other connection at 10 ms and sat on it unpolled. The health check, which has nothing to do with this loop, waited 95 ms for a pool that was doing no work. In production this is a pool timeout, or a deadlock when the loop body itself needs a connection. The post ["FuturesUnordered and the order of futures"](https://without.boats/blog/futures-unordered/) by withoutboats (2024) analyses it as a circular wait in which one of the resources is the task itself: only one part of a task runs at a time. The Rust async working group's vision document tells the same bug as the story "Barbara battles buffered streams".

Two fixes. Spawn the work, so each query is its own task and the stream only buffers `JoinHandle`s (`tokio::spawn(async move { … })` in the `map`; the queries then finish at 10 and 20 ms whatever the loop is doing). Or "buffer data, not code", as the post puts it: run the producers as tasks, send their results over a bounded channel, and let the loop consume data. And when the logic needs a limit, ordering, early exit and error handling at once, a plain loop over a `JoinSet` with a semaphore, as in the previous section, is longer and clearer than a stream chain.

## Blocking the runtime

A Tokio worker thread runs one task at a time and switches only when that task returns `Pending` at an `.await`. Code that runs for a long time without reaching one, a CPU-heavy computation or a synchronous system call, keeps the thread. Every other task queued on it waits. On a current-thread runtime that is the whole program:

```rust
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let start = Instant::now();
    let heartbeat = tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        for _ in 0..6 {
            tick.tick().await;
            println!("heartbeat at {:>3} ms", start.elapsed().as_millis());
        }
    });
    tokio::time::sleep(Duration::from_millis(25)).await;
    tokio::spawn(async move {
        println!("report: generating at {} ms", start.elapsed().as_millis());
        std::thread::sleep(Duration::from_millis(100)); // stands in for 100 ms of CPU or a blocking call
        println!("report: done at {} ms", start.elapsed().as_millis());
    });
    heartbeat.await.unwrap();
}
```

```text
heartbeat at   1 ms
heartbeat at  11 ms
heartbeat at  21 ms
report: generating at 26 ms
report: done at 126 ms
heartbeat at 126 ms
heartbeat at 126 ms
heartbeat at 126 ms
```

The heartbeat missed three ticks, then fired them all at once when it got the thread back (an `interval`'s default `MissedTickBehavior` is `Burst`). Every timer, socket and channel on that runtime was frozen for 100 ms.

The multi-threaded runtime hides this, until it does not. Requests arriving every 200 µs, each awaiting 1 ms of simulated I/O, on four workers, while some tasks run 50 ms of CPU between awaits (three runs each; the program is `tail.rs` beside the lesson):

| Tasks hogging a worker | p50 | p99 | p99.9 |
|---|---|---|---|
| 0 of 4 | 2.3 ms | 2.5–3.1 ms | 2.5–6.5 ms |
| 1 of 4 | 2.3 ms | 2.5–2.6 ms | 2.9–3.0 ms |
| 3 of 4 | 2.3 ms | 3.7–5.4 ms | 4.9–6.6 ms |
| 4 of 4 | 750–800 ms | 1.25–1.40 s | 1.35–1.50 s |

Tokio's work stealing is very good: idle workers take tasks from a busy worker's queue, so a single blocked worker cost almost nothing measurable here, and three cost a millisecond or two at the tail. Then the last worker goes and latency jumps by a factor of three hundred. That is the production shape of this bug: no gradual warning, a cliff when the number of concurrent slow requests reaches the number of cores. A service with 8 workers and a report endpoint that computes for 50 ms is fine at 7 concurrent reports and down at 8.

How long is too long? Alice Ryhl's ["Async: What is blocking?"](https://ryhl.io/blog/async-what-is-blocking/) (2020) gives the rule of thumb Tokio's maintainers use: no more than 10 to 100 microseconds between `.await`s. Parsing a small JSON body is fine. Hashing a password, resizing an image, compressing a response body of megabytes, or walking a large data structure is not.

### `spawn_blocking` and the blocking pool

`tokio::task::spawn_blocking(f)` runs a synchronous closure on a separate pool of threads and gives you a `JoinHandle` to await. The runtime builder's docs give the pool's defaults: at most 512 threads (`max_blocking_threads`), and idle ones exit after 10 seconds (`thread_keep_alive`). When all are busy, the `spawn_blocking` docs say, new tasks are queued. Three properties follow:

- **It is for blocking I/O, and acceptable for short CPU bursts.** The pool is sized for threads that mostly wait. 512 threads doing CPU work on 8 cores is 512-way oversubscription. Ryhl's article rates the pool poorly suited to expensive CPU-bound work, and the `spawn_blocking` docs suggest limiting such work with a semaphore, which is exactly what this repository's `HASH_PERMITS` does around Argon2.
- **It cannot be cancelled.** The docs say so plainly: blocking tasks cannot be aborted, because they are not async. Dropping the `JoinHandle` detaches the closure; it runs to completion. At shutdown, the runtime waits indefinitely for started blocking tasks unless you use `shutdown_timeout`.
- **It is not for work that runs forever.** A loop reading a serial port or consuming a blocking queue takes a pool thread permanently; give it a dedicated `std::thread`.

A pool of two with five 100 ms jobs shows the queueing, and that the async side is unaffected:

```text
async task still running at 11 ms
blocking job 0 finished at 100 ms
blocking job 1 finished at 100 ms
blocking job 2 finished at 200 ms
blocking job 3 finished at 200 ms
blocking job 4 finished at 300 ms
```

Its relative, `tokio::task::block_in_place(f)`, runs `f` on the current worker thread after handing that worker's other tasks to another thread. It avoids moving data to another thread, which is its only advantage, and its docs list the costs: it panics on a current-thread runtime (so it breaks `#[tokio::test]`), it cannot be cancelled, and any other future running concurrently in the same task (a `join!` or `select!` sibling) is suspended for the duration. It is rarely right; reach for it only when the data cannot be made `'static` and the call is known to be short.

### CPU-bound work: a dedicated pool, bridged with `oneshot`

For CPU work, use a pool sized to the cores, which is what rayon is, and bring the answer back through a `oneshot` channel so the awaiting task never blocks:

```rust
/// Runs `checksum` on rayon's pool and awaits the answer without blocking a Tokio worker.
async fn checksum_off_runtime(data: Vec<u8>) -> u64 {
    let (tx, rx) = oneshot::channel();
    rayon::spawn(move || {
        // If the caller was cancelled, nobody is listening: ignore the error.
        let _ = tx.send(checksum(&data));
    });
    rx.await.expect("the rayon job panicked")
}
```

Ryhl's article gives this pattern and its one danger: never wait for rayon by blocking (a `par_iter()` called directly inside an async function blocks the worker for the whole computation). The rayon pool also needs admission control under load: put a semaphore or a bounded queue in front of it, or a burst of requests queues unbounded CPU work in rayon's deque instead. The [fearless concurrency](/learn/rust/concurrency-and-async/fearless-concurrency-for-real) lesson covers rayon itself.

### The usual suspects

What blocks a runtime in real services, in rough order of how often it shows up in a review:

- **`std::thread::sleep`** in async code, usually in a retry loop. Use `tokio::time::sleep`.
- **Synchronous file I/O** (`std::fs::read_to_string` on a request path). Use `tokio::fs`, which itself runs on `spawn_blocking`, or read at startup.
- **DNS through `std::net::ToSocketAddrs`**, which calls the system's blocking resolver. Use `tokio::net::lookup_host`, or resolve once at startup.
- **A `std::sync::Mutex` held for a long time**, or contended by many threads. Short sections are fine (the [shared state lesson](/learn/rust/concurrency-and-async/shared-state-in-async) measured them); a lock held around a computation stalls every worker that wants it.
- **Synchronous HTTP clients** (`reqwest::blocking`, `ureq`) called from async code: each call holds a worker for a whole network round trip.
- **CPU work that grew.** The serialisation of a 20 KB response is fine; the same code on a 20 MB export is not, and nothing in the code changed.

## Timeouts and retries are part of the same budget

Every `.await` that touches the network needs a timeout, because a peer that stops answering holds everything you gave the request: a permit, a connection, a slot in a bounded queue. Without one, a dependency that hangs turns your limits into a deadlock that clears only when TCP gives up, minutes later. The [cancellation lesson](/learn/rust/concurrency-and-async/tasks-cancellation-and-structured-concurrency) covers `tokio::time::timeout` and what it cancels; the rule here is that the timeout is what makes a concurrency limit safe.

Retries are load you create yourself. A client that retries every failure three times turns an overloaded dependency's 1,000 requests a second into 4,000 at the worst moment; immediate retries from many clients arrive in synchronised waves. Retry only what the error says can succeed later, with exponential backoff and random jitter, under a retry budget; [timeouts, retries and backoff](/learn/networking/networking-in-practice/timeouts-retries-and-backoff) derives the numbers and [idempotency and retries](/learn/system-design/building-blocks/idempotency-and-retries) makes the second attempt safe.

## What the community settled on, and where it still argues

Settled:

- **Tokio's documentation**: channel capacity is key to robust programs; `spawn_blocking` for blocking code, a specialised pool such as rayon for CPU-bound work, semaphores to limit it; `block_in_place` with its listed caveats.
- **Ryhl's "Async: What is blocking?"**: 10 to 100 µs between awaits; `spawn_blocking` for blocking I/O, rayon plus `oneshot` for CPU work, a dedicated thread for work that runs forever.
- **Bounded by default.** Tokio's `mpsc::channel` requires a capacity, and the unbounded one has a separate, longer name. This repository's only `mpsc` channel is bounded at 64.

Still argued:

- **Is an unbounded channel ever right?** Yes, where the number of messages is bounded by something else: one message per connection or per task, a shutdown signal, a reply path (a `oneshot` is unbounded in this sense too). The dissenting view, that every queue needs a number, is the safer default; when you do use `unbounded_channel`, write the bound that makes it safe in a comment.
- **Streams or tasks for concurrency.** `buffer_unordered` is concise and needs no `'static` data; the without.boats post argues for "buffer data, not code" because of the polling hazard. This course: streams for short, self-contained futures consumed by a tight loop; spawned tasks with a semaphore when the futures hold resources or the loop body awaits.
- **`spawn_blocking` for CPU work.** Common, and fine for an occasional few milliseconds; for sustained CPU work, rayon (or a dedicated runtime) keeps CPU-bound threads to the number of cores.

## When to break the rule

- **Unbounded is fine when something else bounds it**: a `oneshot`, one control message per task, a channel whose producer is itself behind a semaphore. Say what the bound is.
- **Blocking is fine where nothing else runs**: at startup before the server accepts connections (read the config file with `std::fs`), in `main` after shutdown, in a `#[tokio::test]` helper that builds fixtures.
- **A short computation stays inline.** Moving 50 µs of work to `spawn_blocking` costs a thread hand-off and a wake-up each way; measured cost matters more than the rule.
- **`send().await` inside a pipeline is right**, even though it waits: between internal stages, waiting *is* the backpressure. Shed at the edge, wait in the middle.

## How it fails in production

**Symptom: memory climbs steadily during a traffic peak, then the pod is OOM-killed; after restart, clients report events that were acknowledged and never processed.** Diagnosis: an unbounded channel (or an unbounded `Vec` of spawned tasks, or a `FuturesUnordered` fed without limit) between a fast producer and a slow consumer; a heap profile shows the queue's nodes. Fix: bound it, decide what the producer does when it is full (wait, 503, drop and count), and persist what must survive a crash before acknowledging it.

**Symptom: every endpoint's latency, health checks included, jumps from milliseconds to seconds at a certain load, while CPU sits at exactly the number of workers.** Diagnosis: CPU work or a blocking call on the async workers; the cliff arrives when slow requests outnumber workers. `tokio-console` shows tasks with long poll durations; a span around the handler shows time spent outside any `.await`. Fix: `spawn_blocking` for blocking I/O, rayon behind a semaphore for CPU work, and a test that sends N+1 slow requests to a runtime with N workers.

**Symptom: database pool timeouts under moderate load while the database is idle.** Diagnosis: the buffered-stream hazard: futures inside a `buffered` stream acquired connections and then were not polled while the loop body awaited something else, or a task held a connection across an unrelated slow call. Fix: spawn the work, or acquire the connection inside the loop body only for the query, and keep pool acquisition timeouts short enough to surface the problem (this repository uses 5 seconds).

## What a reviewer flags

- **`unbounded_channel`, `join_all` or `FuturesUnordered` over input-sized collections.** Bound the queue; limit the fan-out with a semaphore or `buffer_unordered(n)`.
- **A handler that awaits `send()` on a full queue.** At the edge, `try_send` and a 503 with `Retry-After`.
- **Permits acquired inside spawned tasks.** Acquire before spawning, move an owned permit in.
- **A `buffered` stream whose loop body awaits I/O**, especially when the buffered futures hold connections or locks.
- **`std::thread::sleep`, `std::fs`, blocking DNS or a sync HTTP client** inside `async fn`.
- **CPU work in a handler that grows with input size.** `spawn_blocking` or rayon, behind a semaphore.
- **`block_in_place`.** Ask why `spawn_blocking` will not do.
- **A network `.await` with no timeout, or a retry loop with no backoff, jitter or budget.**

## Try it locally

The exercise sandbox has one thread and no blocking pool, so `spawn_blocking`, rayon and the multi-threaded runtime cannot run there. On your machine:

```bash
cargo new blocking-pool && cd blocking-pool
cargo add tokio --features full
# paste solutions/examples/rust/concurrency-and-async/backpressure-and-blocking/blocking_pool.rs into src/main.rs
cargo run --release
```

The program builds a runtime with `max_blocking_threads(2)` and submits five 100 ms jobs. Expect the output shown above: the async timer on time at about 10 ms, then jobs finishing two at a time at 100, 200 and 300 ms. Change the limit to 5 and they all finish at 100 ms.

For the tail-latency table, put `tail.rs` from the same directory in `src/main.rs` and run it with 0 to 4 hogging tasks:

```bash
for hogs in 0 1 3 4; do cargo run -q --release -- $hogs; done
```

Expect p99 around 2.5 ms for 0 and 1, a few milliseconds for 3, and hundreds of milliseconds at 4. On a machine with fewer than five cores, the operating system's scheduler joins in and the numbers are noisier. `queue_growth.rs` reproduces the opening table with `cargo run --release -- unbounded` and `-- bounded`; it reads `/proc/self/statm`, so it runs on Linux only.

## Exercises

```exercise
id: shed-instead-of-queueing
title: "Fix it: a metrics sink that queues without limit"
prompt: |
  Request handlers call `MetricsSink::record` on every request, and a background task ships the
  metrics to the backend one at a time, 10 ms each. When traffic outruns the backend, the queue between
  them grows without bound: the tests record a burst of 1,000 metrics and the sink accepts all of them.

  Make the queue hold at most `CAPACITY` metrics. `record` must never wait (it is not `async`, and it
  runs on request paths): when the queue is full it refuses the metric with `Err(Dropped)` and counts
  it, so `dropped()` reports how many were shed. Metrics that were accepted are still shipped in order.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::sync::mpsc;

    /// The most metrics allowed to wait for the backend at once.
    pub const CAPACITY: usize = 64;

    #[derive(Debug, Clone, PartialEq)]
    pub struct Metric {
        pub name: String,
        pub value: f64,
    }

    /// `record` refused the metric: the queue was full (or the shipper has stopped).
    #[derive(Debug, PartialEq, Eq)]
    pub struct Dropped;

    /// Stands in for the metrics backend: shipping one metric takes 10 ms.
    #[derive(Clone, Default)]
    pub struct Backend {
        received: Arc<Mutex<Vec<Metric>>>,
    }

    impl Backend {
        pub async fn ship(&self, metric: Metric) {
            tokio::time::sleep(Duration::from_millis(10)).await;
            self.received.lock().unwrap().push(metric);
        }

        /// Everything the backend has received, in arrival order.
        pub fn received(&self) -> Vec<Metric> {
            self.received.lock().unwrap().clone()
        }
    }

    pub struct MetricsSink {
        queue: mpsc::UnboundedSender<Metric>,
        dropped: Arc<AtomicU64>,
    }

    impl MetricsSink {
        /// Starts the task that ships queued metrics to `backend`, one at a time.
        pub fn start(backend: Backend) -> Self {
            let (queue, mut pending) = mpsc::unbounded_channel();
            tokio::spawn(async move {
                while let Some(metric) = pending.recv().await {
                    backend.ship(metric).await;
                }
            });
            MetricsSink {
                queue,
                dropped: Arc::default(),
            }
        }

        /// Called on request paths, so it must never wait.
        pub fn record(&self, metric: Metric) -> Result<(), Dropped> {
            self.queue.send(metric).map_err(|_| Dropped)
        }

        /// How many metrics `record` has refused.
        pub fn dropped(&self) -> u64 {
            self.dropped.load(Ordering::Relaxed)
        }
    }
test_file:
  rust: |
    use exercise::*;
    use tokio::time::{Duration, sleep};

    fn metric(n: usize) -> Metric {
        Metric {
            name: format!("requests.{n}"),
            value: n as f64,
        }
    }

    /// Records `n` metrics without yielding, as a burst of requests would.
    fn burst(sink: &MetricsSink, n: usize) -> usize {
        (0..n).filter(|&i| sink.record(metric(i)).is_ok()).count()
    }

    #[tokio::test(start_paused = true)]
    async fn a_metric_reaches_the_backend() {
        let backend = Backend::default();
        let sink = MetricsSink::start(backend.clone());
        assert_eq!(sink.record(metric(1)), Ok(()));
        sleep(Duration::from_millis(15)).await;
        assert_eq!(backend.received(), vec![metric(1)]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_burst_queues_at_most_capacity_metrics() {
        let sink = MetricsSink::start(Backend::default());
        let accepted = burst(&sink, 1000);
        assert_eq!(
            accepted, CAPACITY,
            "a burst of 1,000 while the backend is busy should queue {CAPACITY}, not grow without bound"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn refused_metrics_are_counted() {
        let sink = MetricsSink::start(Backend::default());
        let accepted = burst(&sink, 100);
        assert_eq!(accepted + sink.dropped() as usize, 100);
        assert_eq!(sink.dropped(), 100 - CAPACITY as u64);
    }

    #[tokio::test(start_paused = true)]
    async fn queued_metrics_are_shipped_in_order() {
        let backend = Backend::default();
        let sink = MetricsSink::start(backend.clone());
        burst(&sink, 100);
        sleep(Duration::from_millis(10 * 100 + 5)).await;
        let expected: Vec<Metric> = (0..CAPACITY).map(metric).collect();
        assert_eq!(backend.received(), expected);
    }

    #[tokio::test(start_paused = true)]
    async fn the_sink_accepts_again_once_the_queue_drains() {
        let sink = MetricsSink::start(Backend::default());
        burst(&sink, 100);
        assert_eq!(sink.record(metric(999)), Err(Dropped), "the queue is full");
        sleep(Duration::from_millis(10 * CAPACITY as u64 + 5)).await;
        assert_eq!(
            sink.record(metric(1000)),
            Ok(()),
            "the backend has caught up"
        );
    }
hints:
  - "A bounded `mpsc::channel(CAPACITY)` holds the bound for you; the shipper task does not change."
  - "`send().await` would make the request wait. The bounded sender has a method that returns at once with an error when the channel is full."
  - "Count the refusal where you map the error to `Dropped`: `fetch_add` on the `AtomicU64` that is already there."
time_limit_ms: 3000
```

```exercise
id: a-limit-not-a-worker-pool
title: "Make it idiomatic: a concurrency limit, not an asyncio worker pool"
prompt: |
  `fetch_all` is a faithful port of the `asyncio` recipe: put every URL on a queue, start `limit`
  workers, let each take jobs until the queue is empty, and write results into a shared list. Because a
  Tokio `mpsc` receiver has one owner, the port shares it behind a `tokio::sync::Mutex`, and the results
  behind another. Every test passes.

  The reviewer asks for the shape Rust services use for "at most N in flight, results in order":
  either a buffered stream over the URLs, or a `JoinSet` with a `Semaphore` whose permits are acquired
  before each spawn. No shared receiver, no shared results vector, and no `Mutex` or `RwLock` at all.

  Keep `Client` and the signature of `fetch_all` as they are. Done when the tests still pass, clippy is
  quiet, and no lock is left.
languages: [rust]
starter:
  rust: |
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Page {
        pub url: String,
        pub bytes: usize,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct FetchError(pub String);

    /// Stands in for an HTTP client. A fetch takes 10 ms; URLs containing "missing" fail.
    /// It also counts fetches in flight, so tests can check the limit.
    #[derive(Clone, Default)]
    pub struct Client {
        in_flight: Arc<AtomicUsize>,
        most_in_flight: Arc<AtomicUsize>,
    }

    impl Client {
        pub async fn get(&self, url: &str) -> Result<Page, FetchError> {
            let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.most_in_flight.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(10)).await;
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            if url.contains("missing") {
                Err(FetchError(format!("404 for {url}")))
            } else {
                Ok(Page {
                    url: url.to_string(),
                    bytes: url.len() * 100,
                })
            }
        }

        /// The most fetches that were ever in flight at once.
        pub fn most_in_flight(&self) -> usize {
            self.most_in_flight.load(Ordering::SeqCst)
        }
    }

    /// Fetches every URL with at most `limit` requests in flight, and returns the
    /// results in the same order as `urls`.
    pub async fn fetch_all(
        client: &Client,
        urls: Vec<String>,
        limit: usize,
    ) -> Vec<Result<Page, FetchError>> {
        let n = urls.len();
        let (jobs, inbox) = tokio::sync::mpsc::channel(n.max(1));
        for job in urls.into_iter().enumerate() {
            jobs.send(job).await.expect("the inbox is open");
        }
        drop(jobs);

        // Like asyncio: `limit` workers taking jobs from one shared queue.
        let inbox = Arc::new(tokio::sync::Mutex::new(inbox));
        let results = Arc::new(tokio::sync::Mutex::new(vec![None; n]));
        let mut workers = Vec::new();
        for _ in 0..limit {
            let inbox = Arc::clone(&inbox);
            let results = Arc::clone(&results);
            let client = client.clone();
            workers.push(tokio::spawn(async move {
                loop {
                    let job = inbox.lock().await.recv().await;
                    let Some((index, url)) = job else { break };
                    let page = client.get(&url).await;
                    results.lock().await[index] = Some(page);
                }
            }));
        }
        for worker in workers {
            worker.await.expect("a worker panicked");
        }
        let results = results.lock().await;
        results
            .iter()
            .map(|r| r.clone().expect("every job was done"))
            .collect()
    }
test_file:
  rust: |
    use exercise::*;
    use tokio::time::{Duration, Instant};

    fn urls(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("https://example.com/{i}")).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn results_come_back_in_input_order() {
        let client = Client::default();
        let got = fetch_all(&client, urls(7), 3).await;
        let got: Vec<String> = got.into_iter().map(|r| r.unwrap().url).collect();
        assert_eq!(got, urls(7));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failure_stays_in_its_place() {
        let client = Client::default();
        let list = vec![
            "https://example.com/a".to_string(),
            "https://example.com/missing".to_string(),
            "https://example.com/b".to_string(),
        ];
        let got = fetch_all(&client, list, 2).await;
        assert!(got[0].is_ok() && got[2].is_ok(), "got {got:?}");
        assert_eq!(
            got[1],
            Err(FetchError("404 for https://example.com/missing".into()))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn never_more_than_limit_in_flight() {
        let client = Client::default();
        fetch_all(&client, urls(20), 4).await;
        assert_eq!(
            client.most_in_flight(),
            4,
            "20 URLs with a limit of 4 should have exactly 4 in flight at the peak"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_limit_is_used_not_just_respected() {
        let client = Client::default();
        let start = Instant::now();
        fetch_all(&client, urls(12), 3).await;
        assert_eq!(
            start.elapsed(),
            Duration::from_millis(40),
            "12 fetches of 10 ms, 3 at a time, take 40 ms"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn no_urls_means_no_results() {
        let client = Client::default();
        assert!(fetch_all(&client, Vec::new(), 3).await.is_empty());
    }
forbid:
  - pattern: '\b(?:Mutex|RwLock)\b'
    message: "No lock is needed to limit concurrency: let a buffered stream or a semaphore with a JoinSet hold the limit."
hints:
  - "`futures::stream::iter(urls)` turns the list into a stream; `.map(...)` turns each URL into a future that fetches it."
  - "`buffered(limit)` runs at most `limit` of those futures at once and yields their outputs in input order; `.collect()` gathers them into the `Vec`."
  - "The closure passed to `map` must return a future that owns its URL: `move |url| async move { client.get(&url).await }` works because `client` is a shared reference."
time_limit_ms: 3000
```

## Senior signals

- You treat every queue as a decision: its bound, and what the producer does when it is full (wait, shed with a 503, drop and count).
- You can derive a capacity from a latency budget (Little's law) and say why a bigger buffer adds delay, not throughput.
- You limit running work with a semaphore, acquiring before spawning and moving an owned permit into the task.
- You know `buffered` keeps order at the cost of head-of-line blocking, and that futures in a buffered stream only progress when it is polled.
- You can explain "blocking the runtime" as a worker stuck between awaits, cite 10 to 100 µs, and predict the cliff when slow requests outnumber workers.
- You know the blocking pool's defaults (512 threads, queueing beyond, no cancellation) and send CPU work to rayon behind a semaphore, bridged with `oneshot`.
- You put a timeout on every network await and count retries as load you create.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```rust
    use futures::stream::{self, StreamExt};
    use std::time::Duration;

    async fn work(id: u64) -> u64 {
        let ms = [30, 10, 10, 10][id as usize];
        tokio::time::sleep(Duration::from_millis(ms)).await;
        id
    }

    #[tokio::main(flavor = "current_thread", start_paused = true)]
    async fn main() {
        let start = tokio::time::Instant::now();
        let v: Vec<u64> = stream::iter(0..4).map(work).buffered(2).collect().await;
        println!("{v:?} {:?}", start.elapsed());
    }
    ```
  options: ["`[0, 1, 2, 3] 30ms`", "`[0, 1, 2, 3] 40ms`", "`[1, 2, 3, 0] 30ms`", "`[0, 1, 2, 3] 20ms`"]
  answer: 1
  explanation: >-
    buffered(2) starts items 0 and 1. Item 1 finishes at 10 ms, but its output waits behind item 0 in order and still occupies a slot, so nothing new starts until item 0 finishes at 30 ms. Then items 2 and 3 run together and finish at 40 ms. Output is always in input order with buffered; buffer_unordered would have yielded 1 first and started item 2 at 10 ms, finishing everything at 30 ms.
- q: >-
    A handler pushes jobs into a bounded mpsc channel of capacity 1,000 with send().await. The worker falls behind during a spike. What do clients see?
  options: ["Requests that succeed at once, because send buffers beyond capacity", "Requests that hang until a slot frees, holding their connections", "A panic in the handler, because the channel cannot accept the value", "A 503 at once, because send fails when the channel is full"]
  answer: 1
  explanation: >-
    send().await waits for capacity, so each handler parks with its connection, request and any permits held: the backlog moves from the channel into the server's in-flight requests, and clients see latency until their own timeouts fire. try_send returns TrySendError::Full at once, which the handler can turn into a 503 with Retry-After. A bounded Tokio channel never grows beyond its capacity and never panics on full.
- q: |-
    Reviewing this, which line do you ask to change?

    ```rust
    async fn resize_all(images: Vec<Image>) -> Vec<Thumbnail> {
        let permits = Arc::new(Semaphore::new(8));
        let mut tasks = JoinSet::new();
        for image in images {
            let permits = Arc::clone(&permits);
            tasks.spawn(async move {
                let _permit = permits.acquire_owned().await.unwrap();
                make_thumbnail(&image) // ~40 ms of CPU, no await
            });
        }
        tasks.join_all().await
    }
    ```
  options: ["The `Arc::clone`, because cloning an Arc per image is the expensive part", "The `JoinSet`, because `join_all` from futures would avoid spawning", "The `make_thumbnail` call: run it on rayon or `spawn_blocking`", "Only the permit: acquire it before `spawn` so fewer tasks exist"]
  answer: 2
  explanation: >-
    40 ms of CPU with no await inside an async task blocks a Tokio worker; with 8 permits and 8 workers, every worker can be stuck and the whole service stalls. The computation belongs on rayon (bridged with a oneshot) or spawn_blocking, still behind the semaphore. Acquiring the permit before spawning is also an improvement, since it stops thousands of idle tasks being created, but it does not fix the blocked workers. Arc::clone costs nanoseconds, and join_all would run everything on one task with no limit.
- q: >-
    A service uses spawn_blocking for a synchronous PDF renderer that takes 2 seconds per document, with Tokio's default settings. A burst of 2,000 render requests arrives. What happens?
  options: ["Tokio runs at most 512 renders and queues the rest, with no limit on the queue", "Tokio rejects requests beyond 512 with a JoinError that callers must handle", "The async workers block once the blocking pool fills, stalling every request", "Every render runs at once on its own thread, so the burst finishes in 2 seconds"]
  answer: 0
  explanation: >-
    The blocking pool defaults to 512 threads; beyond that, spawn_blocking queues tasks rather than failing, and the queue is unbounded. 512 CPU-bound threads also oversubscribe the cores, so each render slows down. The async workers stay free, but memory and latency grow, and blocking tasks cannot be cancelled when clients give up. A semaphore sized to the cores in front of the renderer, plus load shedding, bounds it.
- q: >-
    On a 4-worker multi-threaded runtime, one rarely used endpoint runs 50 ms of CPU between awaits. Under normal load, at most one or two of these requests run at a time. What does measurement typically show, and what is the risk?
  options: ["Little visible effect, until concurrent slow requests reach the worker count", "Nothing at all, because Tokio preempts tasks that run longer than 10 ms", "Every request's latency grows by about 50 ms, since all workers share one queue", "A steady rise in p99 that grows linearly with each concurrent slow request"]
  answer: 0
  explanation: >-
    Work stealing lets idle workers take tasks queued on a busy one, so one or two blocked workers out of four barely move the tail (measured here: p99 from about 2.5 ms to a few ms). When all four are busy, nothing can run and latency jumps to hundreds of milliseconds. Tokio does not preempt tasks; its cooperative budget only applies when a task touches Tokio resources.
```
