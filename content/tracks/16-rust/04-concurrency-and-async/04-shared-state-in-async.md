---
slug: shared-state-in-async
title: "Shared state in async Rust: which mutex, how long, or no lock at all"
description: Decide where shared state lives in a Tokio service and how tasks reach it, choosing between std::sync::Mutex, tokio::sync::Mutex, a snapshot, an actor and the four channel shapes, with the costs measured and the deadlock a guard across .await causes shown for real.
minutes: 55
difficulty: hard
tags: [rust, async, tokio, mutex, actors, channels, concurrency, languages]
---
A Python service counts session activity in memory and writes each new count to the database. It is `asyncio` code, so its author reached for the `asyncio` lock:

```python
class Sessions:
    def __init__(self, db):
        self._lock = asyncio.Lock()
        self._hits: dict[str, int] = {}
        self._db = db

    async def touch(self, token: str) -> int:
        async with self._lock:
            self._hits[token] = self._hits.get(token, 0) + 1
            await self._db.save_hits(token, self._hits[token])
            return self._hits[token]
```

The lock was never needed for the dictionary: the event loop runs one coroutine at a time and switches only at an `await`, so two lines with no `await` between them are already atomic. What the lock does is hold every other `touch` outside while one of them waits for the database.

Ported in the first month of Rust, it keeps its shape. The engineer looks for "the async mutex", finds `tokio::sync::Mutex`, and the code compiles first time:

```rust
#[derive(Clone)]
pub struct Sessions {
    hits: Arc<tokio::sync::Mutex<HashMap<String, u64>>>,
    db: Db,
}

impl Sessions {
    pub async fn touch(&self, token: &str) -> u64 {
        let mut hits = self.hits.lock().await;
        let n = hits.entry(token.to_string()).or_insert(0);
        *n += 1;
        self.db.save_hits(token, *n).await;
        *n
    }
}
```

With a database write that takes 5 ms and 50 concurrent requests for 50 *different* sessions, on a multi-threaded runtime (the full program is in `solutions/examples`):

```text
50 requests, 50 different sessions: 304.181921ms
```

A reviewer leaves three comments.

1. **The lock is held across the write.** Every request waits for every other request's database round trip, so 32 worker threads serve one session at a time: 50 writes of about 6 ms each, end to end. Above about 160 requests a second, the queue grows without bound.
2. **The async mutex was chosen because the code is async, not because anything needed it.** In Rust, unlike `asyncio`, a lock *is* needed here: Tokio's default runtime polls tasks on many threads at once. The question is which lock and for how long, and the answer for a counter is "the standard one, for nanoseconds".
3. **The next edit will not compile.** Someone reads that `std::sync::Mutex` is faster and swaps it in. The guard is still alive at the `.await`, and axum rejects the handler with an error that does not mention mutexes at all (below).

This lesson is about that decision: where shared state lives in an async service, and how tasks reach it. It builds on the [async mental model](/learn/rust/concurrency-and-async/the-async-mental-model) (an `.await` is a point where the task can be suspended and resumed on another thread) and on [fearless concurrency](/learn/rust/concurrency-and-async/fearless-concurrency-for-real), which covers `Send`, `Sync` and `Arc<Mutex<T>>` between threads.

## The idiom: a short synchronous critical section

```rust
/// The lock lives inside a type whose methods are not `async`,
/// so no caller can hold the guard across an `.await`.
#[derive(Default)]
struct HitCounts(Mutex<HashMap<String, u64>>);

impl HitCounts {
    fn increment(&self, token: &str) -> u64 {
        let mut hits = self.0.lock().expect("no code panics while holding the lock");
        let n = hits.entry(token.to_string()).or_insert(0);
        *n += 1;
        *n
    } // guard dropped here, before anyone awaits
}

#[derive(Clone)]
pub struct Sessions {
    hits: Arc<HitCounts>,
    db: Db,
}

impl Sessions {
    pub async fn touch(&self, token: &str) -> u64 {
        let n = self.hits.increment(token);
        self.db.save_hits_at_least(token, n).await;
        n
    }
}
```

```text
50 requests, 50 different sessions: 6.242725ms
```

Fifty times faster, and the difference is not the mutex's speed. It is that the lock is held for the length of a hash-map update instead of the length of a network round trip. Three things make this the natural shape.

- **`std::sync::Mutex` blocks the thread, and here that is fine.** A blocked thread can run no other task, which sounds alarming in async code. But the critical section is a hash lookup and an increment: tens of nanoseconds, uncontended or not, far below the 10 to 100 µs Tokio's maintainers give as the most a task should run between awaits. A lock that is only ever held that briefly costs less than any machinery to avoid it.
- **The wrapper with synchronous methods makes the mistake unwritable.** `increment` is not `async`, so its guard is dropped before it returns, and no future in the program can ever hold one. The Tokio tutorial's "Shared state" chapter recommends exactly this: wrap the mutex in a struct whose methods lock internally, which, it says, guarantees you will not run into the `Send` error.
- **The write moved out of the lock, and that changed its ordering.** Two concurrent `touch` calls for one session now race to the database: the write of count 2 can land before the write of count 1. The habit's lock was hiding that by serialising everything. The fix belongs in the write, not in a longer lock: `save_hits_at_least` is `UPDATE … SET hits = GREATEST(hits, $2)`, which cannot move backwards. When a side effect really must happen in the same order as the state change, you need a single owner, which is the actor section below. Spotting this is the senior part of the refactor.

## Holding a std guard across `.await`: two ways it fails

[Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) traces the compiler error for a `std::sync::MutexGuard` alive across an `.await` inside a spawned future, including the trap that `drop(guard)` before the `.await` does not satisfy the compiler on rustc 1.98 (it reasons from the variable's scope; a block that ends the scope does). Two things it does not show are what that error looks like in a real service, and what happens when nothing asks for `Send` at all.

### In an axum handler, the error is about `Handler`

Here is the habit with the "faster mutex" swapped in, in a handler:

```rust fails
async fn touch(State(sessions): State<Arc<Sessions>>, Path(token): Path<String>) -> String {
    let mut hits = sessions.hits.lock().unwrap();
    let n = hits.entry(token.clone()).or_insert(0);
    *n += 1;
    sessions.db.save_hits(&token, *n).await;
    n.to_string()
}
```

```text
error[E0277]: the trait bound `fn(State<Arc<Sessions>>, Path<String>) -> ... {touch}: Handler<_, _>` is not satisfied
   --> examples/handler.rs:37:48
    |
 37 |         .route("/sessions/{token}/touch", post(touch))
    |                                           ---- ^^^^^ unsatisfied trait bound
    |                                           |
    |                                           required by a bound introduced by this call
    |
    = help: the trait `Handler<_, _>` is not implemented for fn item `fn(State<Arc<Sessions>>, axum::extract::Path<String>) -> impl Future<Output = String> {touch}`
    = note: Consider using `#[axum::debug_handler]` to improve the error message
```

The error is at the route, not in the handler, and it names neither the mutex nor `Send`. axum implements `Handler` only for async functions whose future is `Send`; when that bound fails, the compiler reports the outermost unmet trait. The note is the way out. With `#[axum::debug_handler]` on the function (axum's `macros` feature), the same mistake is reported where it happens:

```text
error: future cannot be sent between threads safely
  --> examples/handler.rs:23:1
   |
23 | #[axum::debug_handler]
   | ^^^^^^^^^^^^^^^^^^^^^^ future returned by `touch` is not `Send`
   |
   = help: within `impl Future<Output = String>`, the trait `Send` is not implemented for `std::sync::MutexGuard<'_, HashMap<String, u64>>`
note: future is not `Send` as this value is used across an await
  --> examples/handler.rs:28:39
   |
25 |     let mut hits = sessions.hits.lock().unwrap();
   |         -------- has type `std::sync::MutexGuard<'_, HashMap<String, u64>>` which is not `Send`
...
28 |     sessions.db.save_hits(&token, *n).await;
   |                                       ^^^^^ await occurs here, with `mut hits` maybe used later
```

Reach for the attribute on any "`Handler` is not implemented" error; whatever the cause (a non-`Send` future, a handler that is not `async`, an argument that is not an extractor), it reports it at the handler. Its docs say it has no effect in release builds.

### On one thread, it compiles and deadlocks

The `Send` error is the compiler refusing to run your future on several threads. Nothing asks for `Send` when two futures share one task (`tokio::join!`, `select!`), or when tasks are spawned with `spawn_local` on a current-thread runtime. Then the code compiles, and the mistake becomes a hang:

```rust
use std::sync::Mutex;
use std::time::Duration;

static CACHE: Mutex<Vec<String>> = Mutex::new(Vec::new());

async fn refresh() {
    let mut cache = CACHE.lock().unwrap();
    println!("refresh: locked, fetching");
    tokio::time::sleep(Duration::from_millis(10)).await; // the fetch, guard still held
    cache.push("fresh".to_string());
    println!("refresh: done");
}

async fn read() {
    println!("read: locking");
    let n = CACHE.lock().unwrap().len();
    println!("read: {n} entries");
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    tokio::join!(refresh(), read());
    println!("both finished");
}
```

```text
$ timeout 5 target/debug/examples/deadlock; echo "exit status $?"
refresh: locked, fetching
read: locking
exit status 124
```

Trace it. `join!` polls `refresh`, which takes the lock and returns `Pending` at the sleep. It then polls `read`, whose `lock()` finds the mutex held and **blocks the thread**. The timer fires 10 ms later and wakes `refresh`, but the only thread that could poll it is parked inside `read`'s `lock()`, waiting for a guard that only `refresh` can drop. Nothing times out; the process sits at 0% CPU. It hung in three runs out of three, and the same program with `worker_threads = 4` hung too, because the two futures are one task. With two tasks under a `LocalSet` on a current-thread runtime it hangs the same way.

That determinism is what this module's exercises exploit: on one thread, ordering bugs reproduce every time.

### The lints

Clippy catches both shapes before you run anything. `await_holding_lock` is in the `suspicious` group, so it warns by default:

```text
warning: this `MutexGuard` is held across an await point
 --> examples/deadlock.rs:7:9
  |
7 |     let mut cache = CACHE.lock().unwrap();
  |         ^^^^^^^^^
  |
  = help: consider using an async-aware `Mutex` type or ensuring the `MutexGuard` is dropped before calling `await`
note: these are all the await points this lock is held through
 --> examples/deadlock.rs:9:51
  |
9 |     tokio::time::sleep(Duration::from_millis(10)).await; // the fetch, guard still held
  |                                                   ^^^^^
  = note: `#[warn(clippy::await_holding_lock)]` on by default
```

Its documentation names the mutex types of `std::sync` and `parking_lot`. Its sibling `await_holding_refcell_ref` (also `suspicious`) flags a `RefCell` borrow held across an await, which on a single-threaded executor becomes a `BorrowMutError` panic when another task borrows the same cell. `await_holding_invalid_type` lets you add your own types to the list through `clippy.toml`; a team with a guard type of its own (a pooled connection, a span guard) can make it un-holdable the same way.

## What `tokio::sync::Mutex` is for, and what it costs

Tokio's `Mutex` documentation answers "which kind of mutex should you use?" directly: it is fine, and often preferred, to use the standard library's mutex in async code. The async one's feature is that its guard can be held across an `.await`; it is more expensive, so use the blocking one where you can. Its main use case is shared access to an I/O resource such as a database connection, and even there, the same section says, a task that owns the resource and receives messages is often better.

So the legitimate case is a guard that *must* live across an await because the thing it protects is the thing you are awaiting on: the write half of one connection that several tasks send frames to, where interleaved half-frames would corrupt the stream. A counter, a map or a cache entry is never that.

What it costs, measured with rustc 1.98.1 `--release`, Tokio 1.54.2 and parking_lot 0.12.5 on the course's Ryzen 9 9950X3D (32 threads) under WSL2; three runs agreed within 10%:

| Operation (lock, add, unlock) | Time per operation |
|---|---|
| `std::sync::Mutex`, one thread, uncontended | 7.5 ns |
| `parking_lot::Mutex`, one thread, uncontended | 7.5 ns |
| `tokio::sync::Mutex`, one task, uncontended | 27 ns |
| `std::sync::Mutex`, 4 tasks on 4 workers, all contending | 28 ns |
| `parking_lot::Mutex`, 4 tasks on 4 workers | 24 ns |
| `tokio::sync::Mutex`, 4 tasks on 4 workers | 245 ns |
| Actor round trip (`mpsc` send plus `oneshot` reply), one task | 204 ns |
| Actor round trip, 4 tasks on 4 workers | 195 ns |

(Contended rows are wall time divided by the total operations of all four tasks: throughput, not one acquisition's latency. The program is `lock_bench.rs` beside the lesson.)

Uncontended, the async mutex costs about four standard locks, which hardly matters. Contended, it costs about nine, because a waiter is a parked task that must be woken and rescheduled, and Tokio's mutex is strictly first-in, first-out (its docs: the order in which tasks call `lock` is the order in which they acquire it), so it cannot let a running task barge ahead of a sleeping one. Under contention it was slower here than sending a message to an actor and waiting for the reply.

That is why `Arc<tokio::sync::Mutex<…>>` around ordinary data is the async version of the `Arc<Mutex<everything>>` smell that [shared ownership and interior mutability](/learn/rust/ownership-in-practice/shared-ownership-and-interior-mutability) warns about: it compiles everywhere, never produces the `Send` error, and quietly turns every critical section into one that may span a network call. Two details matter when you do use it: cancelling a `lock().await` loses your place in the queue (its docs say so), and holding its guard across an await is still serialisation, only without the compiler error.

### `RwLock`, in both flavours

A read-write lock lets many readers in at once or one writer. Tokio's `RwLock` is write-preferring: its docs say it is fair, using a FIFO queue, and a read lock is not handed out while a write request queued before it is waiting, so readers cannot starve writers. The standard library makes no promise: `std::sync::RwLock`'s docs say the priority policy depends on the operating system, and that a waiting writer might or might not block new readers. Each policy has its failure. With writer preference, one reader that holds its guard across a slow await, plus one queued writer, stops *every* new reader until the slow one finishes: a read lock has become a global pause. With reader preference, a steady stream of readers can keep a writer waiting indefinitely. And a read lock still costs an atomic write to a shared cache line, so for short read-mostly sections on many cores it can lose to a plain mutex. Reach for `RwLock` when reads are long and frequent and writes rare; for configuration-style data, the next section usually beats it.

## Restructure so no lock is needed

The best lock is one you do not need. Four shapes remove most of them.

**Copy out, then await.** Take what you need under the lock (a clone, a number, an `Arc`), drop the guard, then do the slow part. That is `increment` above. The cost is the copy, and the risk is the ordering problem the idiom section described.

**Compute outside, swap in.** Build the new value without holding anything, then take the lock only to install it. The repository's `AudioService::manifest` does this for its cached manifest: the HTTP fetch runs with no guard held, and `let mut cache = self.manifest.write().await;` happens after it.

**Immutable snapshots.** For data that is read on every request and replaced occasionally (configuration, feature flags, a routing table), share an `Arc` of an immutable value and swap the pointer:

```rust
use std::sync::{Arc, RwLock};

pub struct Config {
    pub max_upload_mb: u32,
    pub banner: String,
}

pub struct Live(RwLock<Arc<Config>>);

impl Live {
    pub fn new(config: Config) -> Self {
        Live(RwLock::new(Arc::new(config)))
    }

    /// A snapshot: the lock is held for one reference-count increment.
    pub fn current(&self) -> Arc<Config> {
        Arc::clone(&self.0.read().expect("no code panics while holding the lock"))
    }

    /// A reload builds the next value first, then swaps the pointer.
    pub fn replace(&self, next: Config) {
        *self.0.write().expect("no code panics while holding the lock") = Arc::new(next);
    }
}
```

A request that took a snapshot keeps a consistent view for its whole life, even across a reload, which no per-field lock gives you. The `arc-swap` crate does the same swap without a lock at all, for read paths hot enough that the `RwLock`'s shared counter shows up in a profile; a `watch` channel (below) does it with change notification.

**Per-task ownership.** State that only one task touches needs no sharing: a connection's parser state, a request's scratch buffers, a batch being built. If several tasks each need their own part of a map, shard it (the Tokio tutorial's "Mutex sharding": hash the key to pick one of N mutexes), or give each part an owner. That last option, taken all the way, is the actor.

## Actors: one task owns the state

An actor is a task that owns some state outright and receives commands over a channel. Nothing else can reach the state, so nothing needs a lock; commands that need an answer carry a `oneshot` sender for it. Alice Ryhl, a Tokio maintainer, describes the recipe in ["Actors with Tokio"](https://ryhl.io/blog/actors-with-tokio/) (2021): a private actor struct with a `run` loop, a command enum, and a cloneable handle that holds the `mpsc::Sender` and is the only public type. Here it is for the case Tokio's docs single out, one connection that many tasks write to:

```rust
/// The actor: owns the connection and the sequence number. Nothing else can
/// reach either, so neither needs a lock.
struct Publisher {
    conn: Conn,
    next_seq: u64,
    inbox: mpsc::Receiver<Command>,
}

impl Publisher {
    async fn run(mut self) {
        // `recv` returns `None` once every handle has been dropped.
        while let Some(cmd) = self.inbox.recv().await {
            match cmd {
                Command::Publish { topic, payload, reply } => {
                    let seq = self.next_seq;
                    let frame = format!("{seq} {topic} {payload}");
                    let result = self.conn.write_frame(frame).await.map(|()| seq);
                    if result.is_ok() {
                        self.next_seq += 1;
                    }
                    // The caller may have given up (timed out, been cancelled): fine.
                    let _ = reply.send(result);
                }
            }
        }
        println!("publisher: all handles dropped, {} frames written", self.conn.written.len());
    }
}

/// What the rest of the program holds. Cloning it is cloning a channel sender.
#[derive(Clone)]
pub struct PublisherHandle {
    tx: mpsc::Sender<Command>,
}
```

```rust
impl PublisherHandle {
    pub fn new(conn: Conn) -> (Self, tokio::task::JoinHandle<()>) {
        // Bounded: when the broker is slow, publishers wait instead of queueing without limit.
        let (tx, inbox) = mpsc::channel(32);
        let actor = Publisher { conn, next_seq: 1, inbox };
        (PublisherHandle { tx }, tokio::spawn(actor.run()))
    }

    pub async fn publish(&self, topic: &str, payload: &str) -> Result<u64, PublishError> {
        let (reply, response) = oneshot::channel();
        let cmd = Command::Publish {
            topic: topic.to_string(),
            payload: payload.to_string(),
            reply,
        };
        self.tx.send(cmd).await.map_err(|_| PublishError::Closed)?;
        response
            .await
            .map_err(|_| PublishError::Closed)?
            .map_err(PublishError::Io)
    }
}
```

Three tasks publish through clones of the handle, then the last handle is dropped:

```text
published as Ok(1)
published as Ok(2)
published as Ok(3)
publisher: all handles dropped, 3 frames written
```

What the shape buys:

- **No locks, and the invariant lives in one place.** "Sequence numbers are gapless and match the order frames hit the wire" is true because one loop assigns the number and writes the frame, one command at a time. With a mutex you would have to hold it across the write to get the same guarantee, which is the habit again.
- **Backpressure for free.** The mailbox holds 32 commands. When the broker slows down, `send().await` makes publishers wait instead of growing a queue; the [backpressure lesson](/learn/rust/concurrency-and-async/backpressure-and-blocking) is about choosing that number.
- **Shutdown that follows ownership.** When every handle is dropped, `recv` returns `None`, the loop ends, and the connection is dropped with the actor. No flag, no shutdown message.
- **Cancellation is contained.** If a caller times out while waiting, its `oneshot` receiver is dropped and `reply.send` fails harmlessly; the write it asked for still happens exactly once, because the actor, not the caller, is running it. Compare a caller cancelled while holding a `tokio::sync::Mutex` guard halfway through a two-part write ([cancellation and structured concurrency](/learn/rust/concurrency-and-async/tasks-cancellation-and-structured-concurrency) covers why that can happen at any `.await`).

What it costs:

- **A hop per operation.** About 200 ns per request-and-reply in the table above, against 7.5 ns for an uncontended `std` lock: two channel operations, a task wake-up, often a cross-thread hand-off. Irrelevant beside a network write; decisive for a counter incremented in a hot loop.
- **Serialisation is the point, so it is also the limit.** The actor handles one command at a time. If it awaits a 5 ms database write per command, it does 200 commands a second, exactly like the habit's lock. Actors suit state whose operations are short or inherently serial (one socket); they do not make slow work concurrent.
- **Boilerplate.** A command enum, a handle, a reply channel per request: about 40 lines before the first feature.
- **Cycles.** Ryhl's essay ends with "Beware of cycles": actors holding each other's handles never shut down, and a cycle of bounded channels can deadlock when every mailbox is full. A `oneshot` reply or `try_send` cannot take part in such a deadlock, because neither waits.

The rule this course uses: plain data with short critical sections gets a `std` mutex inside a type with synchronous methods; a resource that must be used serially, or state whose updates must be ordered with a side effect, gets an owner.

## The channel shapes, and what each is for

The actor used two of Tokio's channels. Each shape answers a different question, and picking the wrong one produces bugs that look like logic errors.

| Shape | Senders → receivers | What a receiver sees | When full or slow | Use it for |
|---|---|---|---|---|
| `oneshot` | 1 → 1, one value | Exactly one value, or `Err` if the sender was dropped | Never waits | A reply to a request; a task's result when a `JoinHandle` will not do |
| `mpsc` (bounded) | many → 1 | Every value, in order per sender | `send().await` waits for space | A work queue; an actor's mailbox; fan-in to one socket owner |
| `broadcast` | many → many | Every value, **if it keeps up**; `T: Clone`, cloned per receiver | The oldest value is overwritten; a slow receiver gets `RecvError::Lagged(n)` | Events every subscriber must see: chat rooms, invalidation messages |
| `watch` | many → many | Only the latest value; intermediate ones may be skipped | Never waits; the new value replaces the old | Configuration, shutdown flags, "current state" observers |
| `Notify` | wake-up only, no data | Nothing but a signal | `notify_one` stores one permit if nobody waits | "Something changed, go and look": a background flusher |

The two many-to-many channels differ in exactly the way that matters, so it is worth seeing their edges run:

```rust
#[tokio::main]
async fn main() {
    // broadcast: every subscriber sees every message, if it keeps up.
    let (events, mut slow) = broadcast::channel::<u32>(4);
    for n in 1..=6 {
        events.send(n).expect("there is a subscriber");
    }
    for _ in 0..4 {
        println!("slow subscriber: {:?}", slow.recv().await);
    }
    drop(slow);
    println!("send with no subscribers: {:?}", events.send(7));

    // watch: only the latest value; a reader that was busy skips the middle.
    let (config_tx, mut config_rx) = watch::channel(Arc::new(Config { max_upload_mb: 10 }));
    for mb in [20, 30, 40] {
        config_tx.send_replace(Arc::new(Config { max_upload_mb: mb }));
    }
    config_rx.changed().await.expect("sender alive");
    let current = Arc::clone(&config_rx.borrow_and_update()); // clone the Arc, release the lock
    println!("config reader sees: {current:?}");
    println!("changed again? {:?}", config_rx.has_changed());
}
```

```text
slow subscriber: Err(Lagged(2))
slow subscriber: Ok(3)
slow subscriber: Ok(4)
slow subscriber: Ok(5)
send with no subscribers: Err(SendError(7))
config reader sees: Config { max_upload_mb: 40 }
changed again? Ok(false)
```

Read it line by line. The broadcast channel held four values; six were sent, so 1 and 2 were overwritten, and the slow subscriber's next `recv` reported `Lagged(2)` rather than silently skipping them. The receiver is not closed: the next `recv` returns the oldest value still held, 3. (Capacity is rounded up to a power of two, per the `broadcast` docs.) A subscriber that must not miss events has to treat `Lagged` as "resynchronise from the source of truth", not as an error to log and ignore. `broadcast::Sender::send` also fails when nobody is subscribed, which surprises people who `expect` it on startup before the first subscriber exists.

The watch receiver saw 40 and nothing in between, which is exactly what you want from configuration and exactly wrong for events. Two details from the `watch` docs: inside a `changed()` loop, prefer `borrow_and_update` to `borrow`, or the loop can see the same value twice; and an outstanding borrow holds a read lock on the value, which can block the sender, so clone what you need (an `Arc` here) and let it go. The `Ref` wraps a `std::sync::RwLockReadGuard`, so it is not `Send` either, and the docs warn that holding it across an `.await` where `!Send` futures are allowed can deadlock.

This repository's graceful shutdown uses `watch` the intended way: `serve.rs` creates `watch::channel(false)`, the shutdown future sends `true`, and a drain deadline waits with `wait_for(|started| *started)`. A `bool` that every interested task can observe, with no lock and no lost wake-up.

## Application state in axum, and the pool you already share

axum's documentation, "Sharing state with handlers", lists the `State` extractor first and notes that state is cloned for every request, so it should be cheap to clone: wrap it in an `Arc`, or derive `Clone` on a struct whose fields are already cheap. This app does the second:

```rust repo:crates/api/src/state.rs
//! Shared application state. Cloning is cheap: every field is an `Arc` or a
//! pool handle. Constructed once in `main`, injected into handlers via
//! `State<AppState>`.
```

```rust repo:crates/api/src/state.rs
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: DatabaseConnection,
    pub curriculum: Arc<Curriculum>,
```

Notice what is *not* there: no `Mutex<AppState>`. Read-only things (configuration, the curriculum) are bare `Arc`s, which need no lock. Mutable things live inside the service that owns them, behind that service's methods, so a handler cannot hold a guard at all. That is the wrapper-with-synchronous-methods idiom at the scale of an application.

The most important shared state in the struct is `db`, a connection pool, and it behaves like an async lock with N permits. Its settings, from `connect_db`:

```rust repo:crates/api/src/state.rs
        .max_connections(config.database_pool_max)
        .min_connections(2)
        // SeaORM passes this to sqlx as the acquire timeout: how long a
        // request waits for a free connection before failing fast.
        .acquire_timeout(Duration::from_secs(5))
```

Acquiring a connection is `lock().await` on a pool of 20; holding one across a slow call that does not need it (an HTTP request to a payment provider in the middle of a transaction) is the habit's mistake, with a five-second timeout instead of a queue. The rule carries over: take the connection late, give it back early, and never hold it across an await that is not a query.

One more read of this repository, as a reviewer would. `AudioService` caches its manifest in a `tokio::sync::RwLock`:

```rust repo:crates/core/src/services/audio.rs
    pub async fn manifest(&self) -> AppResult<Arc<Manifest>> {
        if let Some((at, m)) = self.manifest.read().await.as_ref()
            && at.elapsed() < MANIFEST_TTL
        {
            return Ok(m.clone());
        }
```

It does several things right: readers clone an `Arc` and release at once, the fetch runs with no lock held, and a failed fetch serves the stale copy. Two pushes. No guard in this function is held across an `.await`, so `std::sync::RwLock` would do the same job (harmlessly, since it runs once per request, not in a loop). And when the cache expires under load, every concurrent request sees it stale and fetches the manifest itself: a small stampede. That is the one situation where holding an async lock across an await *is* the design: a `tokio::sync::Mutex` (or `OnceCell`-style single flight) taken around the refresh, so one request fetches and the others wait for its result.

### The same question in Go

The Go track's [sharing memory safely](/learn/go/concurrency/sharing-memory-safely) answers this question with the same two tools, mutexes and channels. Two things differ. In Go the mutex sits *beside* the map, and nothing but the race detector at run time notices an access that skips it; in Rust the map is *inside* the `Mutex`, and the borrow checker makes the guard the only way in. And Go has one kind of mutex, because a goroutine blocked on a lock or on I/O is parked by the runtime: holding `sync.Mutex` across a network call is slow in Go, never a deadlock of the scheduler or a compile error. Rust's two mutexes exist because its tasks share threads cooperatively, and the type of the guard records which kind of waiting it is allowed to do.

## What the community settled on, and where it still argues

Settled, and written down:

- **Tokio's `Mutex` docs ("Which kind of mutex should you use?") and the tutorial's "Shared state" chapter**: the standard mutex is the default for data, held briefly and never across an `.await`; the async mutex is for resources a guard must span an await to use; if contention becomes a problem, the tutorial says, the fix is rarely the Tokio mutex (shard, or restructure).
- **Clippy**: `await_holding_lock` and `await_holding_refcell_ref` warn by default.
- **Ryhl's "Actors with Tokio"**: the handle-and-task recipe, a bounded mailbox, shutdown when all handles drop, no cycles of bounded channels.

Still argued:

- **`std` or `parking_lot`.** Since Rust 1.62 (release post, "Thinner, faster mutexes on Linux") the standard mutex is a futex, needs no allocation, and measured the same as `parking_lot` uncontended here, with `parking_lot` about 15% ahead under four-way contention. `parking_lot` still has no poisoning, so `lock()` returns the guard directly, and some teams prefer it for that alone. This course: `std` unless a profile says otherwise; the poisoning `expect` is one line.
- **Actors as the default.** Some teams write every stateful component as an actor; the Tokio docs and the cost table argue for a lock around plain data. The dissent has a point when the state's invariants span an await (the publisher above), and is wrong when the actor wraps a `HashMap` that is updated in nanoseconds. This course: lock for data, owner for resources.
- **`tokio::sync::Mutex` everywhere "to be safe".** It does remove the `Send` errors and the deadlock above, which is why some codebases standardise on it. It does so by permitting guards across awaits, which is the expensive bug the opening measured. This course: no; let the compiler and clippy keep the `std` guard short.

## When to break the rule

- **A guard must span an await by design.** The single-flight refresh above, or exclusive use of one connection for a multi-step exchange where an actor would add nothing. Use `tokio::sync::Mutex`, keep the critical section to that resource, and put a timeout around the whole thing.
- **A tight loop on one task.** Taking a `std` lock once per item in a loop of a million is 7.5 ms of locking; take it once around the loop, as long as the loop has no `.await`.
- **Single-threaded by construction.** Inside a `LocalSet`, or a current-thread runtime that will never become multi-threaded, `Rc<RefCell<_>>` is legal and cheap. Keep `await_holding_refcell_ref` on: the panic it prevents is the single-threaded cousin of the deadlock above.
- **Truly hot reads.** When a snapshot `RwLock` shows up in a profile at tens of millions of reads a second on many cores, `arc-swap` or per-core sharding is worth its dependency.

## How it fails in production

**Symptom: p99 latency of one endpoint climbs in a staircase with traffic while CPU stays low and the database is idle.** Diagnosis: a `tokio::sync::Mutex` (or a single actor) held across an I/O call serialises all requests through one critical section; throughput is capped at one over the call's latency. A span around the lock acquisition shows the time is spent waiting for the lock, not in the call. Fix: move the await out of the critical section, and make the write order-tolerant (`GREATEST`, a version check) or give it a single owner that does not await per item.

**Symptom: a service stops answering under load and never recovers; no panic, no error, CPU near zero; a thread dump shows workers parked in `futex_wait` inside `std::sync::Mutex::lock`.** Diagnosis: a `std` guard held across an await in code that compiled because nothing required `Send` (a `join!` of two futures, a `spawn_local`), or a lock that a worker waits on while the holder's task cannot be polled. Fix: the lint (`await_holding_lock` must not be allowed), the wrapper with synchronous methods, and a block that ends the guard's scope before the await.

**Symptom: after a config push, some instances keep serving the old feature flags; others crash-loop on a lagged-receiver error.** Diagnosis: configuration distributed over `broadcast`. Instances that lagged got `RecvError::Lagged`; one service logged and ignored it and stayed stale, another treated it as fatal. Fix: `watch` for state (a slow reader just sees the latest), `broadcast` only for events, and a `Lagged` arm that resynchronises from the source.

## What a reviewer flags

- **`tokio::sync::Mutex` around plain data.** Use `std::sync::Mutex` inside a type with synchronous methods.
- **Any guard (`MutexGuard`, `RwLock` guards, `watch::Ref`, `RefMut`) alive at an `.await`.** End its scope first; copy out what you need.
- **`drop(guard)` as the fix for the `Send` error.** The compiler goes by scope; use a block or a helper function.
- **`#[allow(clippy::await_holding_lock)]`.** Almost always hiding one of the failures above.
- **Moving an await out of a lock without checking ordering.** Ask what happens when two writes land in the opposite order.
- **An actor with an unbounded mailbox, or two actors with each other's handles.** Bound it; break the cycle.
- **`broadcast` for state, or `Lagged` ignored.** State is `watch`; events need a resync path.
- **A pooled connection held across a call that is not a query.** Acquire late, release early.

## Exercises

```exercise
id: release-before-you-await
title: "Fix it: a page-view counter that cannot be spawned"
prompt: |
  `PageViews::record` counts a view in memory and saves the new count to the database. It works in
  a single-task test, but the tests spawn it, and then it does not compile: the `std::sync::Mutex`
  guard is still alive at the `.await` on the database write.

  Make it compile without changing the mutex type, and without making views wait for each other's
  writes: four views saved at once should take one 10 ms write, not four. The database write is
  already safe to reorder (it keeps the larger count), so the lock only has to cover the increment.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// Stands in for the database. Every write takes 10 ms.
    #[derive(Clone, Default)]
    pub struct Db {
        saved: Arc<Mutex<HashMap<String, u64>>>,
    }

    impl Db {
        /// `UPDATE page_views SET views = GREATEST(views, $2) WHERE page = $1`:
        /// a write that arrives late cannot move the count backwards.
        pub async fn save_views_at_least(&self, page: &str, views: u64) {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let mut saved = self.saved.lock().unwrap();
            let stored = saved.entry(page.to_string()).or_insert(0);
            *stored = (*stored).max(views);
        }

        /// What the database holds for `page`.
        pub fn saved(&self, page: &str) -> Option<u64> {
            self.saved.lock().unwrap().get(page).copied()
        }
    }

    #[derive(Clone)]
    pub struct PageViews {
        counts: Arc<Mutex<HashMap<String, u64>>>,
        db: Db,
    }

    impl PageViews {
        pub fn new(db: Db) -> Self {
            PageViews {
                counts: Arc::default(),
                db,
            }
        }

        /// Counts one view of `page`, saves the new count and returns it.
        pub async fn record(&self, page: &str) -> u64 {
            let mut counts = self.counts.lock().unwrap();
            let views = counts.entry(page.to_string()).or_insert(0);
            *views += 1;
            self.db.save_views_at_least(page, *views).await;
            *views
        }

        /// The count held in memory for `page`.
        pub fn count(&self, page: &str) -> u64 {
            self.counts.lock().unwrap().get(page).copied().unwrap_or(0)
        }
    }
test_file:
  rust: |
    use exercise::*;
    use tokio::task::JoinSet;
    use tokio::time::{Duration, Instant};

    #[tokio::test(start_paused = true)]
    async fn a_view_is_counted_and_saved() {
        let db = Db::default();
        let views = PageViews::new(db.clone());
        assert_eq!(views.record("/pricing").await, 1);
        assert_eq!(views.record("/pricing").await, 2);
        assert_eq!(views.count("/pricing"), 2);
        assert_eq!(db.saved("/pricing"), Some(2));
    }

    #[tokio::test(start_paused = true)]
    async fn record_can_run_in_a_spawned_task() {
        let views = PageViews::new(Db::default());
        let task = tokio::spawn({
            let views = views.clone();
            async move { views.record("/docs").await }
        });
        assert_eq!(task.await.unwrap(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn views_of_different_pages_are_saved_concurrently() {
        let views = PageViews::new(Db::default());
        let start = Instant::now();
        let mut tasks = JoinSet::new();
        for page in ["/a", "/b", "/c", "/d"] {
            let views = views.clone();
            tasks.spawn(async move { views.record(page).await });
        }
        tasks.join_all().await;
        assert_eq!(
            start.elapsed(),
            Duration::from_millis(10),
            "four 10 ms writes should overlap; one write at a time would take 40 ms"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn views_of_the_same_page_are_saved_concurrently_too() {
        let db = Db::default();
        let views = PageViews::new(db.clone());
        let start = Instant::now();
        let mut tasks = JoinSet::new();
        for _ in 0..5 {
            let views = views.clone();
            tasks.spawn(async move { views.record("/").await });
        }
        let mut returned = tasks.join_all().await;
        returned.sort();
        assert_eq!(
            returned,
            vec![1, 2, 3, 4, 5],
            "each view gets its own count"
        );
        assert_eq!(
            start.elapsed(),
            Duration::from_millis(10),
            "the lock should be released before the write"
        );
        assert_eq!(
            db.saved("/"),
            Some(5),
            "the database ends at the latest count"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_lock_is_free_while_a_write_is_in_flight() {
        let views = PageViews::new(Db::default());
        let writer = tokio::spawn({
            let views = views.clone();
            async move { views.record("/slow").await }
        });
        // Let the spawned task start its write, then read while it is in flight.
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert_eq!(
            views.count("/slow"),
            1,
            "the count is visible during the write"
        );
        assert_eq!(writer.await.unwrap(), 1);
    }
hints:
  - "The compiler decides what a future holds from each variable's scope, not from where it is moved, so `drop(counts)` before the `.await` is not enough."
  - "Put the critical section in a block that evaluates to the new count, or in a private method that is not `async`: either way the guard is gone before anything awaits."
  - "Switching to `tokio::sync::Mutex` compiles, but the guard then spans the write and the timing tests see 40 ms instead of 10."
time_limit_ms: 3000
```

```exercise
id: one-owner-for-the-connection
title: "Make it idiomatic: give the audit connection one owner"
prompt: |
  `AuditLog` lets many request handlers write to one connection to the audit store. Lines must be
  written one at a time, in order, with gapless sequence numbers, so the author put the connection and
  the counter behind a `tokio::sync::Mutex` and holds it across each write. Every test passes.

  The reviewer quotes Tokio's `Mutex` documentation: for shared access to an I/O resource, a task that
  owns the resource and receives messages is often better. Rewrite `AuditLog` as an actor:

  - one spawned task owns `Conn` and the sequence number, and nothing else can reach them;
  - `AuditLog` is a cheap, cloneable handle holding the sender of a **bounded** `mpsc` mailbox, and
    each request carries a `oneshot` sender for its reply;
  - when every handle has been dropped, the task's loop ends and the connection is dropped (closed).

  Keep `Conn` and the public signatures as they are. Done when the tests still pass, clippy is quiet,
  and no `Mutex`, `RwLock` or unbounded channel is left.
languages: [rust]
starter:
  rust: |
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::sync::{Mutex, mpsc};

    /// Stands in for one connection to the audit store. Lines must be written one
    /// at a time and in order; each write takes 1 ms. Dropping the connection
    /// closes it.
    pub struct Conn {
        wire: mpsc::UnboundedSender<String>,
    }

    impl Conn {
        pub fn new(wire: mpsc::UnboundedSender<String>) -> Self {
            Conn { wire }
        }

        pub async fn write_line(&mut self, line: String) {
            tokio::time::sleep(Duration::from_millis(1)).await;
            let _ = self.wire.send(line);
        }
    }

    impl Drop for Conn {
        fn drop(&mut self) {
            let _ = self.wire.send("CLOSE".to_string());
        }
    }

    struct Inner {
        conn: Conn,
        next_seq: u64,
    }

    /// Shared by every request handler that needs to record an audit event.
    #[derive(Clone)]
    pub struct AuditLog {
        inner: Arc<Mutex<Inner>>,
    }

    impl AuditLog {
        pub fn new(conn: Conn) -> Self {
            AuditLog {
                inner: Arc::new(Mutex::new(Inner { conn, next_seq: 1 })),
            }
        }

        /// Writes `event` as `"<seq> <event>"` and returns its sequence number.
        /// Sequence numbers start at 1 and follow the order lines are written in.
        pub async fn record(&self, event: &str) -> u64 {
            let mut inner = self.inner.lock().await;
            let seq = inner.next_seq;
            inner.next_seq += 1;
            inner.conn.write_line(format!("{seq} {event}")).await;
            seq
        }

        /// How many events have been written so far.
        pub async fn written(&self) -> u64 {
            self.inner.lock().await.next_seq - 1
        }
    }
test_file:
  rust: |
    use exercise::*;
    use tokio::sync::mpsc;
    use tokio::task::JoinSet;

    fn log() -> (AuditLog, mpsc::UnboundedReceiver<String>) {
        let (wire, lines) = mpsc::unbounded_channel();
        (AuditLog::new(Conn::new(wire)), lines)
    }

    async fn next_lines(lines: &mut mpsc::UnboundedReceiver<String>, n: usize) -> Vec<String> {
        let mut got = Vec::new();
        for _ in 0..n {
            got.push(
                lines
                    .recv()
                    .await
                    .expect("the connection should still be open"),
            );
        }
        got
    }

    #[tokio::test(start_paused = true)]
    async fn events_get_increasing_sequence_numbers() {
        let (audit, mut lines) = log();
        assert_eq!(audit.record("login alice").await, 1);
        assert_eq!(audit.record("login bob").await, 2);
        assert_eq!(audit.record("logout alice").await, 3);
        assert_eq!(
            next_lines(&mut lines, 3).await,
            ["1 login alice", "2 login bob", "3 logout alice"]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_callers_are_written_one_at_a_time_in_order() {
        let (audit, mut lines) = log();
        let mut tasks = JoinSet::new();
        for user in 0..5 {
            let audit = audit.clone();
            tasks.spawn(async move { (audit.record(&format!("user-{user}")).await, user) });
        }
        let results = tasks.join_all().await;
        let mut seqs: Vec<u64> = results.iter().map(|(seq, _)| *seq).collect();
        seqs.sort();
        assert_eq!(seqs, [1, 2, 3, 4, 5], "every event gets its own number");
        let written = next_lines(&mut lines, 5).await;
        for (seq, user) in results {
            let expected = format!("{seq} user-{user}");
            assert_eq!(
                written[seq as usize - 1],
                expected,
                "line {seq} on the wire should be the event that was given number {seq}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn written_counts_every_event() {
        let (audit, _lines) = log();
        assert_eq!(audit.written().await, 0);
        for event in ["a", "b", "c"] {
            audit.record(event).await;
        }
        assert_eq!(audit.written().await, 3);
    }

    #[tokio::test(start_paused = true)]
    async fn the_handle_can_be_shared_across_tasks() {
        fn shareable<T: Clone + Send + Sync + 'static>() {}
        shareable::<AuditLog>();
    }

    #[tokio::test(start_paused = true)]
    async fn the_connection_closes_once_every_handle_is_dropped() {
        let (audit, mut lines) = log();
        let other = audit.clone();
        audit.record("deploy v42").await;
        drop(audit);
        other.record("deploy v43").await;
        drop(other);
        let mut rest = Vec::new();
        while let Some(line) = lines.recv().await {
            rest.push(line);
        }
        assert_eq!(
            rest,
            ["1 deploy v42", "2 deploy v43", "CLOSE"],
            "after the last handle is dropped, the connection should close (and be dropped)"
        );
    }
forbid:
  - pattern: '\b(?:Mutex|RwLock)\b'
    message: "One task owns the connection and the counter, so no lock is needed: send it a message instead."
  - pattern: '\bunbounded_channel\s*\('
    message: "Give the mailbox a capacity with `mpsc::channel(n)`, so a slow connection makes callers wait instead of growing a queue."
hints:
  - "Define a command enum with a variant per public method; each variant carries a `oneshot::Sender<u64>` for the answer."
  - "Spawn the owner in `AuditLog::new`; its loop is `while let Some(command) = inbox.recv().await { ... }`, and it ends when every sender has been dropped."
  - "A small private helper that creates the `oneshot`, sends the command and awaits the reply keeps `record` and `written` to two lines each."
time_limit_ms: 3000
```

## Senior signals

- You default to `std::sync::Mutex` in async code, held for nanoseconds inside a type with synchronous methods, and can quote Tokio's own docs for it.
- You can say what the async mutex is for (a guard that must span an await on a resource) and what it costs: about 4× uncontended and 9× contended here, plus FIFO waits.
- You recognise the "`Handler` is not implemented" error as a non-`Send` future and reach for `#[axum::debug_handler]`.
- You know that holding a `std` guard across an await compiles when nothing needs `Send`, and deadlocks on one thread, deterministically.
- When you move an await out of a critical section, you check what reordered writes do, and make them monotonic or give them one owner.
- You write an actor as a private task plus a cloneable handle with a bounded mailbox, know it costs a ~200 ns hop and serialises its work, and never build cycles of bounded channels.
- You pick `oneshot`, `mpsc`, `broadcast`, `watch` or `Notify` by what a receiver must see, and treat `Lagged` as a resync.
- You see a connection pool as an async semaphore and hold connections only across queries.

## Check yourself

```quiz
- q: |-
    Does this compile?

    ```rust fails
    use std::sync::{Arc, Mutex};

    async fn save(_n: u64) {}

    async fn bump(counter: Arc<Mutex<u64>>) {
        let mut n = counter.lock().unwrap();
        *n += 1;
        let value = *n;
        drop(n);
        save(value).await;
    }

    #[tokio::main]
    async fn main() {
        let counter = Arc::new(Mutex::new(0));
        tokio::spawn(bump(counter)).await.unwrap();
    }
    ```
  options: ["Yes: the guard is dropped before the `.await`, so the future is `Send`", "Yes, but it deadlocks when two tasks call `bump` at once", "No: the compiler judges by the variable's scope, which still spans the `.await`", "No: `std::sync::Mutex` cannot be locked inside an `async fn`"]
  answer: 2
  explanation: >-
    On rustc 1.98 the error is "future cannot be sent between threads safely", pointing at the guard and at the await, even though drop(n) runs first: the locals a future saves are computed from scopes, not from moves. A block that ends the guard's scope, or a synchronous helper method, compiles. Locking a std mutex inside an async fn is legal and common, and there is no deadlock because the guard is released before the await once the code compiles.
- q: |-
    What does this print?

    ```rust
    use tokio::sync::broadcast;

    #[tokio::main]
    async fn main() {
        let (tx, mut rx) = broadcast::channel::<u32>(2);
        for n in 1..=4 {
            tx.send(n).unwrap();
        }
        println!("{:?}", rx.recv().await);
        println!("{:?}", rx.recv().await);
    }
    ```
  options: ["`Err(Lagged(2))` then `Ok(3)`: the oldest two were overwritten", "`Ok(3)` then `Ok(4)`: the receiver silently skips to the newest", "It panics: the third `send` fails because the channel is full", "`Ok(1)` then `Ok(2)`: the channel keeps every message for each receiver"]
  answer: 0
  explanation: >-
    A broadcast channel of capacity 2 keeps the two newest values; sending 3 and 4 overwrote 1 and 2. A receiver that had not seen them gets RecvError::Lagged(2) on its next recv, is not closed, and then receives the oldest retained value, 3. Senders never wait or fail for being full; that is the difference from mpsc. A receiver that must not miss events has to resynchronise when it lags.
- q: |-
    Reviewing this handler, which change do you ask for?

    ```rust
    async fn charge(State(app): State<AppState>, Json(req): Json<Charge>) -> Result<Json<Receipt>, ApiError> {
        let mut ledger = app.ledger.lock().await; // tokio::sync::Mutex<Ledger>
        ledger.reserve(req.account, req.cents)?;
        let receipt = app.payments.charge(&req).await?; // HTTP call, ~300 ms
        ledger.commit(req.account, req.cents);
        Ok(Json(receipt))
    }
    ```
  options: ["Wrap the whole handler in `spawn_blocking` so the lock cannot block the runtime", "Reserve under a short lock, release it, call the provider, then commit or undo", "Switch to `std::sync::Mutex`, which is about four times cheaper per lock", "Replace the mutex with a `broadcast` channel so each request sees the ledger"]
  answer: 1
  explanation: >-
    Holding the lock across a 300 ms HTTP call caps the whole service at about three charges a second. Reserve (a short critical section), drop the guard, make the call, then take the lock again to commit or release the reservation; the reservation is what keeps the ledger consistent while the lock is free. A std mutex with the same structure would not compile in a handler, because its guard would be held across the await. spawn_blocking is for blocking code, and broadcast distributes events, not shared mutable state.
- q: >-
    An actor owns a cache and, for each Get message that misses, awaits a 5 ms database read before replying. Under load, about how many Get messages per second can it answer when every one misses?
  options: ["About 6,400, because Tokio runs it on all 32 worker threads", "Unlimited, because the mailbox makes the callers wait instead", "About 200, because it handles one message at a time", "About 5 million, because an actor round trip costs about 200 ns"]
  answer: 2
  explanation: >-
    An actor processes its mailbox sequentially, so an await inside the loop serialises every request behind it: one over 5 ms is 200 per second, exactly like a lock held across the read. The 200 ns round trip is the actor's overhead, not its throughput when each message waits on I/O. A bounded mailbox makes callers wait rather than growing memory, but does not raise throughput. Fix it by spawning the read and replying from that task, or by not routing reads through the actor.
- q: >-
    Many request handlers read the current feature flags on every request; an admin endpoint replaces them a few times a day; a background task must notice each change to rebuild an index. Which design fits best?
  options: ["A `broadcast` channel of flag sets, one receiver per handler", "An actor that owns the flags and answers a Get message per request", "A `watch` channel of `Arc<Flags>`; handlers clone the `Arc`", "A `tokio::sync::Mutex<Flags>` locked by each handler for the request"]
  answer: 2
  explanation: >-
    watch keeps only the latest value, readers borrow it and clone the Arc in nanoseconds, and the background task awaits changed() to rebuild. broadcast would make every handler a subscriber that can lag, and stores every intermediate version. A tokio mutex held for the request serialises handlers for nothing. An actor adds a ~200 ns hop and serialises every read of data that never changes between reloads.
- q: >-
    With a write-preferring `tokio::sync::RwLock`, task A holds a read guard across a 2-second HTTP call. Task B then calls `write().await`. Task C then calls `read().await`. What happens to C?
  options: ["C panics with a deadlock error, which Tokio detects at run time", "C gets a read guard at once, because readers never wait for readers", "C gets the lock before B, because reads are always cheaper than writes", "C waits until A finishes and then until B releases the write lock"]
  answer: 3
  explanation: >-
    Tokio's RwLock is fair: requests are queued FIFO, and a read is not granted while a write requested before it is waiting. So B waits for A's slow call, and C waits behind B. One reader holding a guard across a slow await has paused every new reader. The std RwLock makes no such promise either way; its policy depends on the operating system. Tokio does not detect deadlocks.
```
