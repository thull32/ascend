---
slug: tasks-cancellation-and-structured-concurrency
title: "Tasks, cancellation and structured concurrency: what happens when a future is dropped"
description: Treat cancellation as drop at an .await, know every place a drop comes from (select!, timeouts, aborts, shutdown, a client that disconnects from axum), read Tokio's cancel-safety documentation and fix the select! loop that loses bytes, own every task with JoinSet or a TaskTracker, propagate deadlines by hand, stop work cooperatively with a CancellationToken, and shut a service down gracefully.
minutes: 50
difficulty: hard
tags: [rust, async, tokio, cancellation, select, joinset, cancellation-token, graceful-shutdown, structured-concurrency, languages]
---
An asyncio handler places an order, reserves stock and sends a receipt in the background, the way most Python services do it:

```python
async def place_order(order: Order) -> int:
    order_id = await db.insert_order(order.sku)
    await db.reserve_stock(order.quantity)
    asyncio.create_task(send_receipt(order_id))  # fire and forget
    return order_id
```

Ported to axum in the first month, it keeps its shape:

```rust
async fn place_order(State(app): State<App>, Json(order): Json<Order>) -> Json<u64> {
    let id = app.db.insert_order(&order.sku).await;
    app.db.reserve_stock(order.quantity).await;
    tokio::spawn(send_receipt(id)); // fire and forget
    Json(id)
}
```

Run it with two clients and a deploy one second in (the whole program is in `solutions/examples`; the insert takes 30 ms, the stock update 200 ms, the receipt 500 ms): the first client gives up after 100 ms, the second waits for its answer.

```text
$ curl -s --max-time 0.1 -H 'content-type: application/json' -d '{"sku":"mug","quantity":2}' http://127.0.0.1:47312/orders; echo "client 1: curl exit $?"
client 1: curl exit 28
$ curl -s --max-time 5 -H 'content-type: application/json' -d '{"sku":"lamp","quantity":1}' http://127.0.0.1:47312/orders
2
```

The server's output when it exits:

```text
at exit: 2 orders, 1 units reserved
```

Two orders exist and only the second one's stock was reserved. No error was logged, no exception was raised, and no receipt was sent to anyone. The review:

1. **The handler can stop at any `.await`, silently.** When client 1 disconnected, axum dropped the handler's future while it was waiting on `reserve_stock`. The order row stayed, the reservation never happened, and there is no `except CancelledError` or `finally` in Rust to notice.
2. **`tokio::spawn` with the handle thrown away has no owner.** Nobody can stop the receipt task, nobody waits for it, and when the deploy ended `main`, the runtime dropped it mid-send. This is the Rust version of the leaked goroutine in [goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes), with the opposite failure: Go's leaks run forever; Rust's are cancelled without a trace.
3. **Nothing has a deadline.** A mail provider that hangs keeps the receipt task alive until the process dies.

## The idiom: decide what may be cut short, and own every task

```rust
async fn place_order(State(app): State<App>, Json(order): Json<Order>) -> Json<u64> {
    // The two writes run in a task the request does not own, so a client that
    // gives up cannot cut the update in half.
    let (db, tasks) = (app.db.clone(), app.tasks.clone());
    let placing = app.tasks.spawn(async move {
        let id = db.insert_order(&order.sku).await;
        db.reserve_stock(order.quantity).await;
        tasks.spawn(send_receipt(id)); // tracked: shutdown waits for it
        id
    });
    Json(placing.await.expect("placing an order should not panic"))
}
```

`app.tasks` is a `tokio_util::task::TaskTracker`; after the server stops accepting, `main` closes it and waits for it with a deadline. The same two clients, and the server's output:

```text
receipt sent for order 1
receipt sent for order 2
tasks drained: true
at exit: 2 orders, 3 units reserved
```

In a real service the two writes belong in one database transaction, which makes the half-done state impossible whatever happens to the task; the services module's lesson on databases covers that. What carries over to every service is the question this lesson teaches you to ask at each `.await`: *if this future is dropped here, what state is left behind?* And for every `spawn`: who owns this task, how does it stop, and who waits for it?

## Cancellation is drop

A Rust future is cancelled by being dropped. It does not run again, so it stops at the `.await` where it was last suspended. The values it holds are dropped in the usual order, so destructors run: guards release locks, files close, a `Drop` impl can log. Nothing else runs. The code after that `.await` never executes, there is no exception to catch, and the future is not told. A two-step transfer under a `timeout` that fires between the steps:

```rust
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::{sleep, timeout};

struct Ledger {
    balances: Mutex<[i64; 2]>, // [alice, bob]
}

struct Step(&'static str);

impl Drop for Step {
    fn drop(&mut self) {
        println!("  drop: {}", self.0); // destructors still run
    }
}

impl Ledger {
    async fn write(&self, account: usize, delta: i64) {
        sleep(Duration::from_millis(30)).await; // stands in for a database round trip
        self.balances.lock().unwrap()[account] += delta;
    }

    async fn transfer(&self, amount: i64) {
        let _step = Step("transfer's locals");
        self.write(0, -amount).await;
        println!("  debited alice");
        self.write(1, amount).await; // cancelled while waiting here
        println!("  credited bob");
    }
}

#[tokio::main]
async fn main() {
    let ledger = Ledger {
        balances: Mutex::new([100, 100]),
    };
    let result = timeout(Duration::from_millis(45), ledger.transfer(30)).await;
    println!("timeout result: {result:?}");
    println!("balances: {:?}", ledger.balances.lock().unwrap());
}
```

```text
  debited alice
  drop: transfer's locals
timeout result: Err(Elapsed(()))
balances: [70, 100]
```

Thirty units left the ledger. Compare the other two models. In asyncio, `task.cancel()` raises `CancelledError` inside the coroutine at its next `await`, so `try`/`finally` runs and can even `await` cleanup. In Go, nothing can stop a goroutine from outside; it stops when its own code sees a cancelled `context` and returns ([goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes)). Rust's design is the cheapest of the three, since any future can be cancelled with no cooperation and no runtime support, and the least forgiving: the only cleanup is a destructor, and destructors cannot `.await`. (That is why the budget hold in [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) releases itself in `Drop` by *spawning* the database update.)

## Where drops come from

Every one of these drops a future that may be half-way through its work:

- **A `select!` branch that loses.** `select!` returns when the first branch completes and drops the others.
- **A timeout.** `tokio::time::timeout` drops the inner future when it elapses, as above.
- **An abort.** `JoinHandle::abort`, `AbortHandle::abort`, `JoinSet::abort_all` and dropping a `JoinSet` drop the task's future the next time the runtime would poll it.
- **A caller that stops polling.** `try_join!` returning on the first error drops the others; an outer `timeout` or `select!` drops everything inside it.
- **Runtime shutdown.** When `main` returns, the runtime drops every task that is still running: the receipt in the opening.
- **A client that disconnects.** An axum handler is a future that hyper polls; when the connection closes, hyper drops it. Measured with axum 0.8.9 and hyper 1.13.1 over HTTP/1.1, a handler that sleeps 2 seconds, and `curl --max-time 0.5`:

```rust
async fn report() -> &'static str {
    let t0 = Instant::now();
    let mut probe = CancelProbe {
        t0,
        finished: false,
    };
    println!("{:>5} ms  handler starts", t0.elapsed().as_millis());
    tokio::time::sleep(Duration::from_secs(2)).await; // a slow query
    println!(
        "{:>5} ms  handler finished the query",
        t0.elapsed().as_millis()
    );
    probe.finished = true;
    "done"
}
```

```text
    0 ms  handler starts
  499 ms  handler future dropped before it finished
    0 ms  handler starts
 2001 ms  handler finished the query
```

The first request was cancelled the moment its client left; the second, from a client willing to wait, ran to the end. That is usually what you want for reads (no point computing an answer nobody will receive) and exactly what you do not want for a multi-step write.

## Cancel safety

Tokio's documentation for `select!`, in its section "Cancellation safety", defines the term: a future is cancel safe when it is "a no-op to drop that future and recreate it". The definition comes from the place it matters most, a `select!` in a loop, where every losing branch is dropped and recreated on the next pass. The documentation adds a rule for your own code: cancellation always happens at an `.await`, so a function is cancel safe if it behaves correctly when restarted from any of its `.await`s.

Tokio documents this per method, in a "Cancel safety" section. A few that matter in service code:

| Method | Cancel safe? | What its documentation says happens on a drop |
|---|---|---|
| `mpsc::Receiver::recv` | Yes | It is "guaranteed that no messages were received on this channel" |
| `mpsc::Sender::send` | No | The message was not sent, and "the message is dropped and will be lost"; use `reserve`, then send through the `Permit` |
| `AsyncReadExt::read`, `read_buf` | Yes | "No data was read" |
| `AsyncReadExt::read_exact` | No | "Some data may already have been read into `buf`" |
| `AsyncBufReadExt::read_line` | No | Data may have been read "and this data is lost" |
| `AsyncWriteExt::write_all` | No | Listed in `select!`'s documentation among the methods that can lose data |
| `Mutex::lock`, `Semaphore::acquire`, `Notify::notified` | No, mildly | Nothing is lost except "your place in the queue" |

`read_exact` is the classic bug. A connection reader that also sends a heartbeat every 10 ms:

```rust
async fn read_frames_lossy(mut conn: impl AsyncRead + Unpin) -> Vec<u64> {
    let mut frames = Vec::new();
    let mut heartbeat = interval(Duration::from_millis(10));
    loop {
        let mut frame = [0u8; 8];
        tokio::select! {
            res = conn.read_exact(&mut frame) => match res {
                Ok(_) => frames.push(u64::from_be_bytes(frame)),
                Err(_) => return frames, // end of stream
            },
            _ = heartbeat.tick() => println!("  heartbeat"),
        }
    }
}
```

The peer sends frames 1, 2 and 3, with frame 2 split in halves 25 ms apart. Fed the same bytes, the lossy loop and the fixed one below:

```text
read_exact: [1, 8589934592]
read_buf:   [1, 2, 3]
```

When the heartbeat won, `read_exact` had consumed the first four bytes of frame 2 into a local array; dropping the future dropped them. The next `read_exact` read the second half of frame 2 and the first half of frame 3 as one frame (`0x0000000200000000`), and the stream ended mid-frame. The fix is to keep the state that must survive a lost race *outside* the `select!`, in a buffer the loop owns, and to read with a method that is cancel safe:

```rust
async fn read_frames(mut conn: impl AsyncRead + Unpin) -> Vec<u64> {
    let mut frames = Vec::new();
    let mut buf = BytesMut::with_capacity(64);
    let mut heartbeat = interval(Duration::from_millis(10));
    loop {
        while buf.len() >= 8 {
            frames.push(buf.get_u64()); // a whole frame is buffered: take it
        }
        tokio::select! {
            res = conn.read_buf(&mut buf) => match res {
                Ok(0) | Err(_) => return frames, // end of stream
                Ok(_) => {}
            },
            _ = heartbeat.tick() => println!("  heartbeat"),
        }
    }
}
```

This is the shape of the Tokio tutorial's "Framing" chapter, and of `tokio_util::codec`. The other two fixes are to keep one future alive across iterations (pinned, below) or to move the reading into its own task that sends complete frames down a channel, since `recv` is cancel safe. The first exercise is this bug.

## `select!` in practice

- **Random or biased.** By default `select!` "randomly picks a branch to check first", so a branch that is always ready cannot starve the others. `biased;` as the first line polls top to bottom instead. The documentation's advice for that mode: put the shutdown branch first, or a busy stream can keep it from ever being polled. Biased is also right when two branches can be ready together and the order matters: a stop request and a timer tick that came due while the loop was busy (the second exercise).
- **Preconditions and `else`.** A branch may carry `, if condition`; a disabled branch is not polled. When every branch is disabled, or every pattern fails to match, the `else` branch runs; without one, `select!` panics.
- **Reusing a future across passes.** A `select!` in a loop creates its futures afresh on every pass, which is wrong for a deadline. A batcher that should flush every 200 ms, fed a message every 50 ms, flushed nothing until the producer stopped:

```rust
async fn batch_pinned(mut rx: mpsc::Receiver<u32>, t0: Instant) {
    let mut batch = Vec::new();
    let deadline = sleep(WINDOW);
    tokio::pin!(deadline); // one timer, polled by reference on every pass
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Some(m) => batch.push(m),
                None => break,
            },
            () = &mut deadline => {
                println!("{:>4} ms  flush {batch:?}", t0.elapsed().as_millis());
                batch.clear();
                deadline.as_mut().reset(Instant::now() + WINDOW);
            }
        }
    }
    println!("{:>4} ms  final flush {batch:?}", t0.elapsed().as_millis());
}
```

```text
restarting timer:
 615 ms  final flush [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]
pinned deadline:
 201 ms  flush [0, 1, 2]
 403 ms  flush [3, 4, 5, 6]
 604 ms  flush [7, 8, 9, 10]
 614 ms  final flush [11]
```

The "restarting" version had `_ = sleep(WINDOW) =>` as its branch: a new 200 ms timer on every message. `tokio::pin!` fixes the future in place so `&mut deadline` can be polled again on the next pass without being recreated; `reset` moves it.

`select!` is the wrong tool when you want every result (`join!`, a `JoinSet`), when the losing work should continue (spawn it and select on `&mut handle`: losing that branch drops only a reference, and even dropping the handle would only detach the task), and when a branch's handler does long work, because while a handler runs, no other branch is polled.

## Owning tasks

`tokio::spawn` returns a `JoinHandle`, and the handle's documentation is explicit: a `JoinHandle` *detaches* the task when it is dropped. Dropping it does not cancel anything:

```rust
use std::time::Duration;
use tokio::time::sleep;

#[tokio::main]
async fn main() {
    let handle = tokio::spawn(async {
        sleep(Duration::from_millis(50)).await;
        println!("detached task still ran");
    });
    drop(handle); // detaches: the task keeps running

    let handle = tokio::spawn(async {
        sleep(Duration::from_millis(50)).await;
        println!("aborted task ran"); // never printed
    });
    handle.abort(); // cancels: the task's future is dropped at its next poll
    println!("aborted: {:?}", handle.await.map_err(|e| e.is_cancelled()));

    sleep(Duration::from_millis(100)).await;
}
```

```text
aborted: Err(true)
detached task still ran
```

A detached task is the leaked goroutine: no owner, no way to stop it, and its panic is a line on stderr ([errors as values](/learn/rust/errors-and-types/errors-as-values) traces that). The owner's tool for a dynamic set of tasks is `tokio::task::JoinSet`. It spawns tasks, returns their results in the order they finish with `join_next`, cancels them with `abort_all`, and, per its documentation, "When the `JoinSet` is dropped, all tasks in the `JoinSet` are immediately aborted." So the first error can return early and the rest are cleaned up by scope:

```rust
use std::time::Duration;
use tokio::task::JoinSet;
use tokio::time::sleep;

struct Probe(u32);

impl Drop for Probe {
    fn drop(&mut self) {
        println!("  probe {} dropped", self.0);
    }
}

/// Stands in for a health check: replica 3 is down and answers fastest.
async fn check(replica: u32) -> Result<u32, String> {
    let _probe = Probe(replica);
    sleep(Duration::from_millis(u64::from(replica) * 10)).await;
    if replica == 3 {
        return Err(format!("replica {replica} is down"));
    }
    Ok(replica)
}

/// Checks every replica at once; the first failure fails the whole check.
async fn check_all(replicas: &[u32]) -> Result<Vec<u32>, String> {
    let mut set = JoinSet::new();
    for &r in replicas {
        set.spawn(check(r));
    }
    let mut healthy = Vec::new();
    while let Some(joined) = set.join_next().await {
        let replica = joined.map_err(|e| format!("check panicked or was cancelled: {e}"))??;
        healthy.push(replica);
    }
    Ok(healthy)
} // on the early return, `set` is dropped here and aborts the checks still running

#[tokio::main]
async fn main() {
    println!("{:?}", check_all(&[1, 2, 5, 3, 8]).await);
    sleep(Duration::from_millis(100)).await; // nothing else prints: the rest were aborted
}
```

```text
  probe 1 dropped
  probe 2 dropped
  probe 3 dropped
Err("replica 3 is down")
  probe 5 dropped
  probe 8 dropped
```

Replicas 5 and 8 were cancelled, not finished: their probes dropped right after the error was returned, because an abort takes effect when the runtime next handles the task. The rest of the toolbox: `JoinSet::join_all` waits for everything; `spawn` on a `JoinSet` returns an `AbortHandle` for cancelling one task; `join!` and `try_join!` cover a fixed set of futures without spawning; and `futures::stream::FuturesUnordered` is a `JoinSet` without tasks (concurrent, not parallel, and allowed to borrow), which [backpressure and blocking](/learn/rust/concurrency-and-async/backpressure-and-blocking) uses with a bound.

## Structured concurrency in today's Rust

Structured concurrency means that concurrent work cannot outlive the scope that started it: a function that spawns children returns only after they have finished or been cancelled, and their errors reach it. [Scoped threads](/learn/rust/concurrency-and-async/fearless-concurrency-for-real) give exactly that for OS threads. There is no async equivalent, and the reason is specific. Without Boats' essay ["The Scoped Task trilemma"](https://without.boats/blog/the-scoped-task-trilemma/) (2023) states it: "Any sound API can only provide at most two of the following three desirable properties": concurrency with the parent, parallelism with the parent, and borrowing from the parent. A thread scope gets all three by blocking its thread. An async scope cannot block, and it cannot rely on a destructor to wait for its children either, because in Rust any value can be leaked without its destructor running.

What you can have today:

| Tool | Concurrent | Parallel | Borrows from the parent | Children cannot outlive it |
|---|---|---|---|---|
| `join!`, `try_join!`, `select!`, `FuturesUnordered` | yes | no | yes | yes: they are part of the parent's future |
| `JoinSet` | yes | yes | no (`'static`) | yes, when it is dropped or drained |
| `TaskTracker` with `close` and `wait` | yes | yes | no | when you wait for it |
| `async-scoped`'s `scope_and_block` | yes | yes | yes | yes, by blocking the thread |
| `async-scoped`'s `scope_and_collect` | yes | yes | yes | only if you keep a promise the compiler cannot check (it is `unsafe`) |

The working rule: borrowing and no spawning (`join!` family) for work inside a request; `JoinSet` for a dynamic set of children owned by one function; a `TaskTracker` owned by the service for tasks that outlive requests. Go's `errgroup` corresponds to `JoinSet` plus a `CancellationToken`.

## Timeouts everywhere, and deadlines by hand

`tokio::time::timeout(duration, future)` wraps any future and returns `Err(Elapsed)` if it does not finish in time, dropping it. Every network call needs one. What Rust lacks is Go's `context.Context`: nothing carries a request's deadline down the call stack for you. A timeout per call is the habit, and it does not bound the request:

```rust
use std::time::Duration;
use tokio::time::error::Elapsed;
use tokio::time::{Instant, sleep, timeout, timeout_at};

async fn call(ms: u64) -> u64 {
    sleep(Duration::from_millis(ms)).await; // stands in for a downstream request
    ms
}

/// A timeout per call: each one is "within budget", the request is not.
async fn handle_per_call() -> Result<u64, Elapsed> {
    let a = timeout(Duration::from_millis(200), call(120)).await?;
    let b = timeout(Duration::from_millis(200), call(120)).await?;
    Ok(a + b)
}

/// One deadline for the whole request, passed down: each call gets what is left.
async fn handle(deadline: Instant) -> Result<u64, Elapsed> {
    let a = timeout_at(deadline, call(120)).await?;
    let b = timeout_at(deadline, call(120)).await?;
    Ok(a + b)
}

#[tokio::main]
async fn main() {
    let t0 = Instant::now();
    let r = handle_per_call().await;
    println!("per-call timeouts: {r:?} after {} ms", t0.elapsed().as_millis());

    let t0 = Instant::now();
    let r = handle(t0 + Duration::from_millis(200)).await;
    println!("one deadline:      {r:?} after {} ms", t0.elapsed().as_millis());
}
```

```text
per-call timeouts: Ok(240) after 242 ms
one deadline:      Err(Elapsed(())) after 201 ms
```

Pass an `Instant` deadline as a parameter and use `timeout_at` at each call. It is more typing than Go's `ctx`, and it has one advantage: dropping a future on timeout cancels all of it, including calls that ignore deadlines, which a Go `context` cannot force. (A `tower` timeout layer can also bound every request to an axum service as a whole.)

Tests of timing code use Tokio's paused clock: `#[tokio::test(start_paused = true)]` starts the runtime with time frozen, and whenever every task is waiting on a timer, Tokio advances the clock straight to the next one. A test of a five-second timeout takes microseconds and gives the same interleaving on every run, which is how both exercises below can assert elapsed times exactly.

## Cooperative cancellation, when drop is not enough

Drop stops work at any `.await`. Some work must instead finish its current step and clean up: a worker in the middle of a job, a refresher halfway through writing a cache, a consumer that must commit the offset it just processed. Then cancellation has to be a *request* the task observes at points it chooses. The ecosystem's type for that is `tokio_util::sync::CancellationToken` (tokio-util 0.7.20, which this lesson's manifest adds; the exercise sandbox does not have it, and a `tokio::sync::watch` channel does the same job there):

- `cancel()` cancels the token and every token derived from it with `child_token()`; cancelling a child does not touch its parent, so a service can cancel one connection's work or everything.
- `cancelled()` returns a future that completes on cancellation, and is cancel safe, so it belongs in a `select!`.
- `drop_guard()` returns a guard that cancels the token when dropped: cancellation that follows a scope.
- `run_until_cancelled(fut)` returns `None` and *drops* `fut` if the token is cancelled first. That is cancellation by drop again, so use it only around work that is cancel safe.

The pattern is to observe the token only while waiting, never around a step:

```rust
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, timeout};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// Takes jobs until shutdown. A job that has started always finishes:
/// cancellation is only observed while waiting for the next one.
async fn worker(id: u32, mut jobs: mpsc::Receiver<u32>, shutdown: CancellationToken, t0: Instant) {
    loop {
        let job = tokio::select! {
            biased; // check shutdown first, so a busy queue cannot starve it
            () = shutdown.cancelled() => break,
            job = jobs.recv() => match job {
                Some(job) => job,
                None => break,
            },
        };
        sleep(Duration::from_millis(40)).await; // the job: not inside the select!
        println!("{:>4} ms  worker {id} finished job {job}", t0.elapsed().as_millis());
    }
    println!("{:>4} ms  worker {id} stopped", t0.elapsed().as_millis());
}

#[tokio::main]
async fn main() {
    let t0 = Instant::now();
    let shutdown = CancellationToken::new();
    let tracker = TaskTracker::new();
    let (tx, rx) = mpsc::channel(16);
    for job in 1..=10 {
        tx.send(job).await.unwrap();
    }
    tracker.spawn(worker(1, rx, shutdown.child_token(), t0));
    tracker.close(); // no more tasks will be added

    sleep(Duration::from_millis(100)).await; // ... then SIGTERM arrives
    println!("{:>4} ms  shutdown requested", t0.elapsed().as_millis());
    shutdown.cancel();
    let drained = timeout(Duration::from_secs(5), tracker.wait()).await.is_ok();
    println!("{:>4} ms  drained: {drained}", t0.elapsed().as_millis());
}
```

```text
  41 ms  worker 1 finished job 1
  82 ms  worker 1 finished job 2
 101 ms  shutdown requested
 124 ms  worker 1 finished job 3
 124 ms  worker 1 stopped
 124 ms  drained: true
```

Job 3 was in progress when shutdown came; it finished, and the worker stopped before taking job 4. The `timeout` around `tracker.wait()` is the other half: cooperation is a promise, and a deadline makes sure a worker that does not keep it cannot hold the process forever.

## Graceful shutdown of a service

Put together, a service stops in this order: receive the signal (SIGTERM from the orchestrator, Ctrl-C locally); stop accepting connections and let open requests finish; cancel the token that background loops watch; wait for tracked tasks; and bound each wait with a deadline that fits inside the platform's grace period. This application's server does the first two with axum's `with_graceful_shutdown`, plus a deadline of its own (`crates/api/src/serve.rs`):

```rust repo:crates/api/src/serve.rs
let (draining_tx, mut draining) = tokio::sync::watch::channel(false);
let server = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
    .with_graceful_shutdown(async move {
        shutdown.await;
        let _ = draining_tx.send(true);
    });
let deadline = async move {
    if draining.wait_for(|started| *started).await.is_ok() {
        tokio::time::sleep(drain_timeout).await;
    } else {
        std::future::pending::<()>().await;
    }
};
tokio::select! {
    result = server.into_future() => result.map(|()| Drain::Clean),
    () = deadline => Ok(Drain::TimedOut),
}
```

and the last step with a `TaskTracker`:

```rust repo:crates/api/src/serve.rs
pub async fn finish_tasks(tasks: &TaskTracker, timeout: Duration) -> bool {
    tasks.close();
    tokio::time::timeout(timeout, tasks.wait()).await.is_ok()
}
```

Read it as a reviewer. The drain deadline starts only when shutdown begins (the `watch` channel says when), not when the server starts. The `select!` between the server and the deadline drops the server future if the deadline wins: cancellation by drop, deliberately, for connections a stalled client would hold open forever. And the tracker's tasks get their own bounded wait after the connections are gone. The full start-up and shutdown recipe, health checks included, belongs to the services module's lesson on configuration and start-up.

## The three questions, in Rust

The Go lesson asks three questions before every `go` statement. They carry over, with different answers:

| Question | Go | Rust with Tokio |
|---|---|---|
| Who owns it? | The function or value that started it | Whoever holds the `JoinHandle`, `JoinSet` or `TaskTracker`; a dropped handle means nobody |
| How does it stop? | Its own code sees a closed channel or a cancelled `context` and returns | Drop (abort, a dropped `JoinSet`, a lost `select!`, a timeout) at any `.await`; or a `CancellationToken` or `watch` it observes, when a step must finish |
| Who waits for it? | A `WaitGroup`, a `done` channel, `errgroup.Wait` | `handle.await`, `join_next`, `join_all`, `tracker.wait()`, always with a deadline at shutdown |

The second row is the real difference. A Go goroutine cannot be stopped from outside, so its leaks run forever. A Rust task can be dropped by anyone holding it, so Rust's characteristic bug is the opposite: work stopped half-way at an `.await` nobody thought about.

## What the community settled on, and where it still argues

Settled: `select!` with cancel-safe branches, documented per method in Tokio; `JoinSet` for owned groups of tasks (stable since Tokio 1.21); `CancellationToken` and `TaskTracker` from `tokio-util` for services; `with_graceful_shutdown` in axum; a timeout on every call that leaves the process.

Argued: whether cancellation by drop is the right default at all. Critics point to exactly this lesson's bugs, which compile and pass most tests; an asynchronous destructor, `std::future::AsyncDrop`, exists only as a nightly experiment (tracking issue #126482), so cleanup that must `.await` has no place to run. Defenders point out that drop-cancellation is what makes `timeout` and `select!` plain library code that works on any future. The second argument is about structured concurrency: the trilemma means any scoped-task design gives something up, and crates such as `async-scoped` choose blocking or `unsafe`.

This course's position: treat every `.await` in a function that changes state as a place it may stop, and make multi-step writes atomic in the database or hand them to an owned task; give every task an owner; use a token only where a step must finish.

## When to break the rule

- **Detached tasks** are acceptable for best-effort work whose loss is harmless (a cache warm-up, a metrics flush that the next one repeats), with a comment saying so.
- **Cancelling non-cancel-safe work** is fine when you are discarding its result anyway: at shutdown, or when the connection it was reading is being closed. `select!`'s documentation makes the same point.
- **Unbounded waits at shutdown** are acceptable only in tests.

## How it fails in production

**Data half-updated after client timeouts.** Symptom: orders without reservations, or debits without credits, at a rate that tracks client timeouts or load-balancer resets. Diagnosis: a handler with two writes separated by an `.await`, dropped when the client went away; the tell is a log line from the first step with nothing from the second. Fix: one transaction, or the writes moved into an owned task as in the idiom; and a test that drops the future between the steps.

**Corrupted or missing messages on a busy connection.** Symptom: rare framing errors or lost messages, correlated with timers or shutdown signals firing. Diagnosis: a `select!` loop with a non-cancel-safe branch (`read_exact`, `read_line`, `write_all`, `Sender::send`). Fix: a buffer owned by the loop with `read_buf`, a pinned future, or a dedicated task and a channel.

**Work lost at every deploy.** Symptom: a few receipts, webhooks or persisted replies missing after each rollout. Diagnosis: detached `tokio::spawn`s, dropped when `main` returned. Fix: a `TaskTracker` or `JoinSet` drained with a deadline after the server stops accepting, which is the failure [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) describes in this application's own history.

**Shutdown hangs until the orchestrator kills the pod.** Symptom: every deploy waits out the full grace period and ends in SIGKILL. Diagnosis: a wait with no deadline: a stalled client holding a connection, or a worker that never checks its token. Fix: a deadline on every stage of shutdown, as `serve.rs` has.

## What a reviewer flags

- **Two writes separated by an `.await` in a handler.** One transaction, or an owned task.
- **`tokio::spawn(...)` whose handle is dropped.** Who owns it? A `JoinSet` or `TaskTracker`.
- **A non-cancel-safe call as a `select!` branch in a loop.** Check the method's "Cancel safety" section.
- **`sleep(...)` created inside a looping `select!` as a deadline.** Pin it outside the loop.
- **A shutdown branch in a `select!` without `biased;`** when another branch can be ready at the same time.
- **A cancellation check around a step that must complete**, or `run_until_cancelled` around non-cancel-safe work. Observe the token only while waiting.
- **A network call with no timeout, or a per-call timeout where the request has a budget.** Pass a deadline and use `timeout_at`.
- **`tracker.wait()` or `handle.await` at shutdown with no deadline.**

## Exercises

Both exercises run on Tokio's current-thread runtime with paused time, where cancellation happens at the same `.await` on every run.

```exercise
id: keep-bytes-across-heartbeats
title: "Fix it: a select! loop that loses half a frame"
prompt: |
  `read_frames` reads 8-byte frames from a connection and calls `heartbeat` every 10 ms while it
  waits. When a frame arrives in two pieces with a heartbeat in between, the frame is corrupted and
  the rest of the stream is misread: `read_exact` is not cancel safe, and every heartbeat that wins
  the `select!` drops the bytes it had already read. Its error handling has a second problem: a
  peer that hangs up part-way through a frame is reported as a clean close.

  Fix it so that no byte is lost when a heartbeat wins the race, a connection that closes between
  frames returns the frames read so far, and one that closes in the middle of a frame is an
  `UnexpectedEof` error. Keep the heartbeats.

  Done when the tests pass.
languages: [rust]
starter:
  rust: |
    use std::io;
    use std::time::Duration;
    use tokio::io::{AsyncRead, AsyncReadExt};
    use tokio::time::{Instant, interval_at};

    /// Reads 8-byte big-endian frames from `conn` until the peer closes it, and
    /// calls `heartbeat` every `every` while it waits (the protocol needs a
    /// keep-alive). A connection that closes part-way through a frame is an
    /// `UnexpectedEof` error.
    pub async fn read_frames<R, F>(
        mut conn: R,
        every: Duration,
        mut heartbeat: F,
    ) -> io::Result<Vec<u64>>
    where
        R: AsyncRead + Unpin,
        F: FnMut(),
    {
        let mut frames = Vec::new();
        let mut ticks = interval_at(Instant::now() + every, every);
        loop {
            let mut frame = [0u8; 8];
            tokio::select! {
                res = conn.read_exact(&mut frame) => match res {
                    Ok(_) => frames.push(u64::from_be_bytes(frame)),
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(frames),
                    Err(e) => return Err(e),
                },
                _ = ticks.tick() => heartbeat(),
            }
        }
    }
test_file:
  rust: |
    use exercise::*;
    use std::io;
    use std::time::Duration;
    use tokio::io::{AsyncWriteExt, DuplexStream, duplex};
    use tokio::time::sleep;

    // Time is paused: sleeps cost nothing and every run interleaves the same way.
    // The peer writes into one end of an in-memory pipe; `read_frames` reads the other.

    const HEARTBEAT: Duration = Duration::from_millis(10);

    fn frame(n: u64) -> [u8; 8] {
        n.to_be_bytes()
    }

    /// Runs `peer` against `read_frames` and returns its result and the number of heartbeats.
    async fn run<P, Fut>(peer: P) -> (io::Result<Vec<u64>>, u32)
    where
        P: FnOnce(DuplexStream) -> Fut,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let (ours, theirs) = duplex(64);
        let peer = tokio::spawn(peer(theirs));
        let mut beats = 0;
        let got = read_frames(ours, HEARTBEAT, || beats += 1).await;
        peer.await.expect("the peer should not panic");
        (got, beats)
    }

    #[tokio::test(start_paused = true)]
    async fn reads_whole_frames_until_the_peer_closes() {
        let (got, _) = run(|mut peer| async move {
            for n in [1, 2, 3] {
                peer.write_all(&frame(n)).await.unwrap();
            }
        })
        .await;
        assert_eq!(got.unwrap(), vec![1, 2, 3]);
    }

    #[tokio::test(start_paused = true)]
    async fn an_empty_connection_has_no_frames() {
        let (got, _) = run(|peer| async move { drop(peer) }).await;
        assert_eq!(got.unwrap(), Vec::<u64>::new());
    }

    #[tokio::test(start_paused = true)]
    async fn sends_heartbeats_while_the_peer_is_quiet() {
        let (got, beats) = run(|mut peer| async move {
            sleep(Duration::from_millis(35)).await;
            peer.write_all(&frame(7)).await.unwrap();
        })
        .await;
        assert_eq!(got.unwrap(), vec![7]);
        assert_eq!(beats, 3, "heartbeats at 10, 20 and 30 ms");
    }

    #[tokio::test(start_paused = true)]
    async fn a_frame_split_across_a_heartbeat_arrives_intact() {
        let (got, beats) = run(|mut peer| async move {
            peer.write_all(&frame(1)).await.unwrap();
            let two = frame(2);
            peer.write_all(&two[..4]).await.unwrap();
            sleep(Duration::from_millis(25)).await; // a slow network, mid-frame
            peer.write_all(&two[4..]).await.unwrap();
            peer.write_all(&frame(3)).await.unwrap();
        })
        .await;
        assert_eq!(
            got.unwrap(),
            vec![1, 2, 3],
            "frame 2 arrived in two halves with heartbeats in between; no byte may be lost"
        );
        assert_eq!(beats, 2, "heartbeats at 10 and 20 ms");
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_closed_mid_frame_is_an_error() {
        let (got, _) = run(|mut peer| async move {
            peer.write_all(&frame(1)).await.unwrap();
            peer.write_all(&[0, 0, 0]).await.unwrap(); // three bytes of a frame, then gone
        })
        .await;
        let err = got.expect_err("three bytes of a frame is a truncated stream, not a clean close");
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    }
hints:
  - "Where do the bytes of a half-read frame live? In a local array inside the future that `select!` drops. They have to live somewhere that survives the loop's next pass."
  - "`read_buf` is cancel safe: if the heartbeat wins, no bytes were read. Read into a `bytes::BytesMut` owned by the loop, and take frames out of it with `get_u64` when 8 bytes are there."
  - "With your own buffer, `read_buf` returning 0 means the peer closed. Whether that is a clean close or a truncated frame depends on what is left in the buffer."
time_limit_ms: 3000
```

```exercise
id: stop-with-a-signal
title: "Make it idiomatic: stop the refresher with a signal, not a flag"
prompt: |
  `Refresher` keeps a value fresh from a background task and already has an owner's API: `start`
  spawns the task and `stop` asks it to finish and waits. A refresh that has started must finish
  and store its value, so aborting the task would be wrong. Every test passes. The shape is the
  Python `threading.Event` habit: an `AtomicBool` the loop checks, with a 10 ms sleep so that it
  checks often. The task wakes 100 times a second to find nothing to do, and `stop` is only as
  prompt as the polling.

  Rewrite the stop signal the way a Tokio reviewer expects: the loop waits on the refresh interval
  and on a stop signal at the same time in a `select!`, and observes the signal only while waiting,
  never in the middle of a refresh. A stop requested during a refresh must win over any tick that
  came due meanwhile; one test checks that fifty times over. Use a channel from `tokio::sync` for
  the signal; no atomics and no polling a channel's state.

  Done when the tests still pass and the checks are quiet: this exercise forbids atomics and the
  polling methods `has_changed`, `try_recv` and `is_cancelled` in your file.
languages: [rust]
starter:
  rust: |
    use std::future::Future;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::task::JoinHandle;
    use tokio::time::{Instant, sleep};

    /// Keeps `latest` fresh by calling `fetch` every `every`, until stopped.
    pub struct Refresher {
        stop: Arc<AtomicBool>,
        task: JoinHandle<()>,
    }

    impl Refresher {
        pub fn start<F, Fut>(every: Duration, latest: Arc<Mutex<Option<u64>>>, mut fetch: F) -> Self
        where
            F: FnMut() -> Fut + Send + 'static,
            Fut: Future<Output = u64> + Send + 'static,
        {
            let stop = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&stop);
            let task = tokio::spawn(async move {
                let mut next = Instant::now() + every;
                while !flag.load(Ordering::SeqCst) {
                    if Instant::now() < next {
                        sleep(Duration::from_millis(10)).await; // look at the flag 100 times a second
                        continue;
                    }
                    let value = fetch().await;
                    *latest.lock().unwrap() = Some(value);
                    next += every;
                }
            });
            Refresher { stop, task }
        }

        /// Stops refreshing and returns once the background task has exited. A
        /// refresh that has already started finishes, and its value is stored.
        pub async fn stop(self) {
            self.stop.store(true, Ordering::SeqCst);
            self.task.await.expect("the refresher should not panic");
        }
    }
test_file:
  rust: |
    use exercise::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::time::{Instant, sleep};

    // Time is paused: an hour passes instantly, and every run interleaves the same way.

    /// A fake rates service. Call n returns n and takes `slow[n]` (default: no time).
    #[derive(Clone, Default)]
    struct Source {
        calls: Arc<Mutex<u64>>,
        slow: Arc<Vec<(u64, Duration)>>,
    }

    impl Source {
        fn fetcher(
            &self,
        ) -> impl FnMut() -> std::pin::Pin<Box<dyn Future<Output = u64> + Send>> + Send + 'static {
            let this = self.clone();
            move || {
                let this = this.clone();
                Box::pin(async move {
                    let n = {
                        let mut calls = this.calls.lock().unwrap();
                        *calls += 1;
                        *calls
                    };
                    if let Some((_, d)) = this.slow.iter().find(|(call, _)| *call == n) {
                        sleep(*d).await;
                    }
                    n
                })
            }
        }

        fn calls(&self) -> u64 {
            *self.calls.lock().unwrap()
        }
    }

    fn latest() -> Arc<Mutex<Option<u64>>> {
        Arc::new(Mutex::new(None))
    }

    #[tokio::test(start_paused = true)]
    async fn refreshes_every_interval() {
        let (source, value) = (Source::default(), latest());
        let refresher = Refresher::start(Duration::from_secs(1), value.clone(), source.fetcher());
        sleep(Duration::from_millis(3_500)).await;
        assert_eq!(source.calls(), 3, "refreshes at 1 s, 2 s and 3 s");
        assert_eq!(*value.lock().unwrap(), Some(3));
        refresher.stop().await;
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_is_fetched_after_stop() {
        let (source, value) = (Source::default(), latest());
        let refresher = Refresher::start(Duration::from_secs(1), value.clone(), source.fetcher());
        sleep(Duration::from_millis(1_500)).await;
        refresher.stop().await;
        let calls = source.calls();
        sleep(Duration::from_secs(3_600)).await;
        assert_eq!(
            source.calls() - calls,
            0,
            "fetches in the hour after stop returned"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn stop_returns_promptly_when_idle() {
        let refresher = Refresher::start(
            Duration::from_secs(3_600),
            latest(),
            Source::default().fetcher(),
        );
        sleep(Duration::from_secs(1)).await;
        let start = Instant::now();
        refresher.stop().await;
        assert!(
            start.elapsed() <= Duration::from_millis(10),
            "stop took {:?} with an hourly refresh and nothing in progress",
            start.elapsed()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_refresh_in_progress_finishes_and_is_stored() {
        // The same scenario fifty times with a fresh refresher, so that a stop
        // which can lose a race shows up on every run, not on some of them.
        for round in 1..=50 {
            let value = latest();
            let source = Source {
                slow: Arc::new(vec![(2, Duration::from_secs(5))]),
                ..Source::default()
            };
            let refresher = Refresher::start(Duration::from_secs(1), value.clone(), source.fetcher());
            sleep(Duration::from_millis(2_500)).await; // call 2 started at 2 s and runs until 7 s
            let start = Instant::now();
            refresher.stop().await;
            assert_eq!(
                source.calls(),
                2,
                "round {round}: no refresh may start once stop has been called"
            );
            assert_eq!(
                *value.lock().unwrap(),
                Some(2),
                "round {round}: stop must let the refresh it interrupted finish and store its value"
            );
            assert_eq!(
                start.elapsed(),
                Duration::from_millis(4_500),
                "round {round}: stop waits for that refresh"
            );
        }
    }
forbid:
  - pattern: 'sync::atomic|Atomic'
    message: "A flag the loop has to look at is the shape to replace: the loop should wait on a stop signal, not check one."
  - pattern: 'has_changed|try_recv|is_cancelled'
    message: "Checking a channel's state in a loop is polling with extra steps. Await the signal inside the select!."
hints:
  - "`tokio::sync::watch::channel(false)` gives you a `Sender` to keep in the `Refresher` and a `Receiver` for the task; `receiver.changed()` completes when a value is sent. A `oneshot` channel works too."
  - "`tokio::time::interval_at(Instant::now() + every, every)` ticks on the refresh schedule. The loop is: `select!` on the stop signal and the tick; after the `select!`, refresh."
  - "After a slow refresh, a tick that came due meanwhile and the stop signal can both be ready. `select!` picks among ready branches at random unless you write `biased;` with the stop branch first."
time_limit_ms: 3000
```

## Senior signals

- You read every `.await` in code that changes state as a point where the function may stop for good, with only destructors running, and ask what that leaves behind.
- You can list where drops come from: a lost `select!` branch, `timeout`, `abort` and a dropped `JoinSet`, a caller that stops polling, runtime shutdown, and an axum client that disconnects.
- You check a method's "Cancel safety" section before putting it in a looping `select!`, and keep state that must survive a lost race outside it.
- You know a dropped `JoinHandle` detaches, and give every task an owner: `join!` for a fixed set, `JoinSet` for a dynamic one, a `TaskTracker` for the service.
- You can explain why scoped async tasks do not exist (the trilemma, and leakable destructors) and what each substitute gives up.
- You pass a deadline down a request and use `timeout_at`, because Rust has no `context`.
- You use a `CancellationToken` (or `watch`) when a step must finish, observe it only while waiting, and bound every shutdown wait with a deadline.

## Check yourself

```quiz
- q: |-
    A caller runs `tokio::time::timeout(Duration::from_millis(50), save(&db))`. Each write takes 40 ms. What has happened when `timeout` returns `Err(Elapsed)`?

    ```rust
    use std::time::Duration;

    pub struct Db;

    impl Db {
        pub async fn write(&self, _key: &str) {
            tokio::time::sleep(Duration::from_millis(40)).await; // a round trip
        }
    }

    pub async fn save(db: &Db) {
        db.write("order").await;
        db.write("stock").await;
        println!("saved");
    }
    ```
  options: ["The order write happened, the stock write did not, and nothing printed", "Both writes completed, because a timeout lets the current step finish", "`save` keeps running in the background and prints when it finishes", "Neither write is kept: a timeout rolls back everything `save` did"]
  answer: 0
  explanation: >-
    timeout drops the inner future when it elapses, and a dropped future stops at the .await where it was suspended: the first write is done, the second never completes, and the println never runs. Rust has no rollback, and the future is not told; only destructors of its live locals run. It does not continue in the background either: that would need tokio::spawn. Making the two writes one transaction is what removes the half-done state.
- q: |-
    In a loop, which branch makes this `select!` lose data?

    ```rust
    tokio::select! {
        msg = rx.recv() => handle(msg),
        n = socket.read_exact(&mut header) => parse(n, &header),
        _ = tick.tick() => send_ping(),
    }
    ```
  options: ["None of them: `select!` only drops futures that have not started", "`socket.read_exact(...)`, because a partial header is dropped with it", "`rx.recv()`, because a message can arrive while the ping is sent", "`tick.tick()`, because a missed tick is lost when another branch wins"]
  answer: 1
  explanation: >-
    read_exact is documented as not cancel safe: if another branch wins, some bytes may already have been read into the buffer and are lost when its future is dropped and recreated. mpsc::Receiver::recv is cancel safe (no message is received when it loses), and an Interval keeps its schedule across passes. select! drops every losing future whether or not it has made progress, which is the whole problem.
- q: |-
    What does this program print?

    ```rust
    use std::time::Duration;

    #[tokio::main]
    async fn main() {
        let handle = tokio::spawn(async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            println!("task finished");
        });
        drop(handle);
        tokio::time::sleep(Duration::from_millis(50)).await;
        println!("main finished");
    }
    ```
  options: ["`main finished`, then `task finished` as the runtime shuts down", "`task finished`, then `main finished`", "Nothing: dropping a `JoinHandle` without awaiting it panics", "`main finished` only, because dropping the handle cancels the task"]
  answer: 1
  explanation: >-
    Dropping a JoinHandle detaches the task: it keeps running, finishes after 10 ms, and main prints after 50 ms. Cancelling needs abort(), or a JoinSet that is dropped. Had main returned first, the runtime would have dropped the still-running task at shutdown and it would never print; nothing runs a task to completion at shutdown.
- q: >-
    A request handler calls three services one after another, each with `timeout(Duration::from_secs(2), ...)`. The service's own SLO is 2 seconds per request. What should the review ask for?
  options: ["Wrapping each call in `tokio::spawn` so the timeouts run in parallel", "Shorter per-call timeouts, about 0.66 seconds each", "One deadline for the request, passed down and used with `timeout_at`", "Nothing: each call is bounded, so the request is bounded too"]
  answer: 2
  explanation: >-
    Per-call timeouts bound each call but let the request take up to 6 seconds; splitting the budget evenly wastes time when the first call is fast and still breaks when it is slow. Rust has no context.Context to carry a deadline, so compute an Instant once and give each call what is left with timeout_at. Spawning does not change how long the handler waits for the results.
- q: >-
    A worker loop uses `select!` with a `CancellationToken`'s `cancelled()` in one branch and `process(job).await` in the other, so a shutdown can interrupt processing. Jobs must not be half-applied. What is wrong?
  options: ["`select!` polls `cancelled()` only after `process` has finished", "Nothing: `cancelled()` is cancel safe, so the select! is too", "`process` is dropped mid-job when shutdown wins the race", "A `CancellationToken` cannot be used inside `select!` at all"]
  answer: 2
  explanation: >-
    Cancel safety is a property of each branch, and the branch that loses is dropped. With process(job) as a branch, shutdown drops it at whatever .await it was on, half-applying the job. The token should be observed only while waiting for the next job: select! between cancelled() and the queue's recv(), then process the job outside the select!. cancelled() is cancel safe, which is why it belongs in select! in the first place.
```
