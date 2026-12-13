---
slug: fearless-concurrency-for-real
title: "Fearless concurrency for real: Send, Sync, scoped threads, locks, channels and rayon"
description: Read Send and Sync as the proof the compiler builds for every thread you start, borrow from the stack with scoped threads instead of cloning for 'static, choose between a lock, an atomic, a channel and a returned value by who owns the result, find the deadlocks and check-then-act races the compiler cannot see, and know from measurement when rayon pays.
minutes: 55
difficulty: medium
tags: [rust, concurrency, threads, send, sync, mutex, atomics, channels, rayon, languages]
---
A Python service counts words across a batch of documents. It uses threads because the documents arrive as a list, and a lock because the threads share one counter:

```python
import threading
from collections import Counter


def count_words(chunks: list[list[str]]) -> Counter:
    counts = Counter()
    lock = threading.Lock()

    def work(chunk: list[str]) -> None:
        for word in chunk:
            with lock:
                counts[word.lower()] += 1

    threads = [threading.Thread(target=work, args=(c,)) for c in chunks]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    return counts
```

The global interpreter lock (GIL) runs one bytecode at a time, so memory is never corrupted; the lock is there only because `counts[word] += 1` is several bytecodes. The price is parallelism. On this lesson's machine (Python 3.14.7, the default GIL build, a 32-thread Ryzen 9 9950X3D under WSL2), 2 million words took 254 ms on one thread and 264 ms on four. Python 3.14's free-threaded build is officially supported ("What's New In Python 3.14", PEP 779, with a single-threaded penalty of roughly 5 to 10%), but it is a separate build you opt into. So the habit is: threads for waiting, `multiprocessing` for computing, a lock around anything shared.

Ported in the first month of Rust, it becomes this. It compiles and it is correct:

```rust
pub fn count_words(text: &str, threads: usize) -> HashMap<String, usize> {
    let counts = Arc::new(Mutex::new(HashMap::new()));
    let mut handles = Vec::new();
    for chunk in split_at_whitespace(text, threads) {
        let chunk = chunk.to_string(); // spawn wants 'static, so copy the input
        let counts = Arc::clone(&counts);
        handles.push(thread::spawn(move || {
            for word in chunk.split_whitespace() {
                *counts
                    .lock()
                    .unwrap()
                    .entry(word.to_lowercase())
                    .or_insert(0) += 1;
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    Arc::try_unwrap(counts).unwrap().into_inner().unwrap()
}
```

Measured on 17.6 MB of text (2 million words over a 5,000-word vocabulary, best of five runs, `rustc 1.98.1` in release mode):

| Version | Time |
|---|---|
| One thread, no lock | 59 ms |
| The port above, 4 threads | 249 to 266 ms |
| The port above, 8 threads | 388 to 390 ms |
| Scoped threads, a map per thread, merged (below), 4 threads | 16.4 to 16.6 ms |

Four threads made it four times *slower* than one, as slow as the Python. A reviewer leaves three comments.

1. **One lock around all the work.** Every word takes the same mutex, so the threads pass the lock's cache line around instead of counting. Rust made the data race impossible; it did not make the design parallel.
2. **`chunk.to_string()` to satisfy `'static`.** The text is copied because `thread::spawn` cannot borrow it. Since Rust 1.63 it does not have to.
3. **Three unwraps to get the result out of a container** that existed only so threads could write into it. The threads should hand their part back.

## The idiom: borrow the input, give each thread its own state, return the result

```rust
fn count_chunk(chunk: &str) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for word in chunk.split_whitespace() {
        *counts.entry(word.to_lowercase()).or_insert(0) += 1;
    }
    counts
}

pub fn count_words(text: &str, threads: usize) -> HashMap<String, usize> {
    let chunks = split_at_whitespace(text, threads);
    thread::scope(|s| {
        let handles: Vec<_> = chunks
            .iter()
            .map(|chunk| s.spawn(move || count_chunk(chunk)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("count_chunk should not panic"))
            .fold(HashMap::new(), merge)
    })
}
```

Nothing is shared while the threads run: each owns its map, borrows its slice of the text, and returns its map through its join handle. No lock, no `Arc`, no copy, and 3.6 times faster than one thread. The rest of this lesson is the reasoning behind this shape: what the compiler proves, the tools for when threads must share, and what it cannot prove for you. It assumes the `Send`/`Sync` trace and the `MutexGuard`-across-`.await` error from [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials), and the `Rc`/`RefCell` material from [shared ownership and interior mutability](/learn/rust/ownership-in-practice/shared-ownership-and-interior-mutability).

## `Send` and `Sync`: the proof behind every thread

Two marker traits carry the whole of Rust's thread safety. They have no methods; they are facts about a type.

- **`Send`**: a value of this type may be moved to another thread, and dropped there.
- **`Sync`**: a `&T` may be used from several threads at once. The standard library's definition is exact: `T` is `Sync` if and only if `&T` is `Send`.

Both are *auto traits*: the compiler implements them for your struct when every field has them, and withholds them when one does not. The Rustonomicon's "Send and Sync" chapter says almost every type is both; the exceptions allow unsynchronised shared mutation, and each has a reason you can derive:

| Type | `Send` | `Sync` | Why |
|---|---|---|---|
| `Rc<T>` | no | no | The count is a plain integer: two threads cloning at once can lose an increment and free the value while in use |
| `Arc<T>` | if `T: Send + Sync` | if `T: Send + Sync` | The count is atomic; every clone hands out `&T` on another thread, and the last may drop `T` there |
| `Cell<T>`, `RefCell<T>` | if `T: Send` | no | They mutate through `&self` with no synchronisation (`RefCell`'s borrow flag is an ordinary integer); moving the whole cell is fine |
| `Mutex<T>` | if `T: Send` | if `T: Send` | Access is exclusive, so `T` only ever moves between threads |
| `RwLock<T>` | if `T: Send` | if `T: Send + Sync` | Readers share `&T` at once |
| `MutexGuard<'_, T>` | no | if `T: Sync` | POSIX requires the locking thread to unlock (the `Send` documentation) |
| `*const T`, `*mut T` | no | no | "More of a lint" (the Rustonomicon): a struct holding one should not become thread-safe by accident |
| `mpsc::Sender<T>`, `Receiver<T>` | if `T: Send` | `Sender` since Rust 1.72; `Receiver` never | One consumer per channel is the design |

So when you write `thread::spawn(move || ...)`, the compiler checks that the closure, meaning every value it captured, is `Send`. A worker handed an `Rc` (output abridged: the notes' code frames are cut):

```rust fails
use std::collections::HashMap;
use std::rc::Rc;
use std::thread;

fn main() {
    let prices: Rc<HashMap<String, u64>> = Rc::new(HashMap::from([("A-1".into(), 250)]));
    let for_worker = Rc::clone(&prices);
    let worker = thread::spawn(move || for_worker.get("A-1").copied());
    println!("{:?}", worker.join().unwrap());
}
```

```text
error[E0277]: `Rc<HashMap<String, u64>>` cannot be sent between threads safely
 --> examples/rc_send.rs:8:32
  |
8 |     let worker = thread::spawn(move || for_worker.get("A-1").copied());
  |                  ------------- -------^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
  |                  |             |
  |                  |             `Rc<HashMap<String, u64>>` cannot be sent between threads safely
  |                  |             within this `{closure@examples/rc_send.rs:8:32: 8:39}`
  |                  required by a bound introduced by this call
  |
  = help: within `{closure@examples/rc_send.rs:8:32: 8:39}`, the trait `Send` is not implemented for `Rc<HashMap<String, u64>>`
note: required because it's used within this closure
note: required by a bound in `spawn`
```

And several threads sharing one `RefCell` (scoped threads, below, let a closure borrow):

```rust fails
use std::cell::RefCell;
use std::thread;

fn main() {
    let seen = RefCell::new(Vec::new());
    thread::scope(|s| {
        for id in 0..4 {
            s.spawn(|| seen.borrow_mut().push(id));
        }
    });
    println!("{:?}", seen.into_inner());
}
```

```text
error[E0277]: `RefCell<Vec<i32>>` cannot be shared between threads safely
 --> examples/refcell_sync.rs:8:21
  |
8 |             s.spawn(|| seen.borrow_mut().push(id));
  |               ----- ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ `RefCell<Vec<i32>>` cannot be shared between threads safely
  |               |
  |               required by a bound introduced by this call
  |
  = help: the trait `Sync` is not implemented for `RefCell<Vec<i32>>`
  = note: if you want to do aliasing and mutation between multiple threads, use `std::sync::RwLock` instead
  = note: required for `&RefCell<Vec<i32>>` to implement `Send`
```

The last note is the `T: Sync` iff `&T: Send` rule at work: the closure captured `&RefCell`. The two messages tell you what to replace. "Cannot be *sent*": a value moves to another thread, so swap the non-`Send` part (`Rc` for `Arc`). "Cannot be *shared*": several threads hold a reference, so swap the unsynchronised interior mutability (`RefCell` for `Mutex` or `RwLock`, `Cell<u64>` for `AtomicU64`).

Both traits are `unsafe` to implement by hand, and that is the escape hatch a frustrated port reaches for: `unsafe impl Send for Cache {}` silences the error and keeps the `RefCell`. `unsafe` means "I have proved this myself"; for a type holding `Rc` or `RefCell` the proof is false, and the data race arrives in production instead of at compile time. A hand-written impl belongs in a crate that builds its own synchronisation and documents why it is sound. In application code it is a review blocker, and the first exercise below is that review.

## `thread::spawn` demands `'static` because the thread may outlive you

`std::thread::spawn` requires `F: FnOnce() -> T + Send + 'static` and `T: Send + 'static`. `Send` is the proof above. `'static` is about time: its documentation says the reason is that "threads can outlive the lifetime they have been created in". Dropping a `JoinHandle` does not stop the thread, it detaches it, so nothing stops a spawned thread from running after the function that started it has returned and its stack frame is gone. A borrow of that frame is therefore rejected:

```rust fails
use std::thread;

fn total_len(lines: &[String]) -> usize {
    let (left, right) = lines.split_at(lines.len() / 2);
    let other = thread::spawn(|| right.iter().map(String::len).sum::<usize>());
    let mine: usize = left.iter().map(String::len).sum();
    mine + other.join().unwrap()
}

fn main() {
    let lines = vec!["a".to_string(), "bb".to_string(), "ccc".to_string()];
    println!("{}", total_len(&lines));
}
```

```text
error[E0521]: borrowed data escapes outside of function
 --> examples/borrow_spawn.rs:5:17
  |
3 | fn total_len(lines: &[String]) -> usize {
  |              -----  - let's call the lifetime of this reference `'1`
  |              |
  |              `lines` is a reference that is only valid in the function body
4 |     let (left, right) = lines.split_at(lines.len() / 2);
5 |     let other = thread::spawn(|| right.iter().map(String::len).sum::<usize>());
  |                 ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
  |                 |
  |                 `lines` escapes the function body here
  |                 argument requires that `'1` must outlive `'static`
```

Cloning the data in (`right.to_vec()`) copies it; an `Arc` changes the caller's types to suit the callee. `thread::spawn` with owned data is right when the thread really lives on its own, like a flusher that runs for the life of the process. For "split the work, run it in parallel, wait for all of it" there is a better tool.

## Scoped threads: borrowing from the stack, with a guarantee

`std::thread::scope`, stable since Rust 1.63, gives the compiler the fact it was missing. Its documentation states the guarantee: every thread spawned in the scope is joined before `scope` returns, so a scoped thread may borrow anything that outlives the scope. The borrow checker then does the rest: shared borrows (`&text`) may go to many threads, a mutable borrow to exactly one, and `chunks_mut` hands each thread its own disjoint `&mut` slice:

```rust
fn scoped(input: &[u64], f: fn(u64) -> u64) -> Vec<u64> {
    let mut out = vec![0; input.len()];
    let chunk = input.len().div_ceil(THREADS).max(1);
    thread::scope(|s| {
        for (inp, outp) in input.chunks(chunk).zip(out.chunks_mut(chunk)) {
            s.spawn(move || {
                for (o, &x) in outp.iter_mut().zip(inp) {
                    *o = f(x);
                }
            });
        }
    });
    out
}
```

Each thread writes its own part of `out` with no lock, because the type system knows the parts do not overlap.

`move` on a scoped closure decides how it captures. Without it, the closure borrows every variable it mentions, including a loop variable that dies with its iteration. When threads share something, take the reference once and move the reference in:

```rust
use std::sync::Mutex;
use std::thread;

fn main() {
    let seen = Mutex::new(Vec::new());
    thread::scope(|s| {
        let seen = &seen; // borrow once, then move the borrow into each thread
        for id in 0..4 {
            s.spawn(move || seen.lock().unwrap().push(id));
        }
    });
    println!("{}", seen.into_inner().unwrap().len());
}
```

```text
4
```

Scoped threads are not cheaper threads. Each `s.spawn` is an OS thread; on this machine a spawn and join cost about 100 µs (2,000 measured), like the 96 µs in Go essentials and about 70 times a goroutine. Use them for a handful of large pieces of work, not a thread per item.

## Joining, and what a panic becomes

`JoinHandle::join` returns `std::thread::Result<T>`, an alias for `Result<T, Box<dyn Any + Send + 'static>>`. The `Err` holds the panic's payload, whatever was passed to `panic!`: usually a `&'static str` or a `String`. It is not an `Error`, so the way to read it is to downcast:

```rust
use std::thread;

fn main() {
    let batch: Vec<u64> = Vec::new();
    let worker = thread::spawn(move || batch[0] * 2); // bug: the batch can be empty

    match worker.join() {
        Ok(v) => println!("result {v}"),
        Err(payload) => {
            // The payload is whatever the panic carried: a &str or a String, usually.
            let msg = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or("non-string panic payload");
            println!("worker panicked: {msg}");
        }
    }
    println!("main carries on");
}
```

```text
thread '<unnamed>' (2423529) panicked at examples/join_panic.rs:5:45:
index out of bounds: the len is 0 but the index is 0
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
worker panicked: index out of bounds: the len is 0 but the index is 0
main carries on
```

A panic ends only its own thread. What happens next is the policy from [errors as values](/learn/rust/errors-and-types/errors-as-values): a panic is a bug report, so `h.join().unwrap()` (or `expect`) is usually right, re-raising it on the joining thread; the `std::thread::Result` documentation names `std::panic::resume_unwind(payload)` to propagate the original payload. Catching and logging is for supervisors of independent jobs. `thread::scope` chooses for you: if a scoped thread panicked and you did not join it, `scope` panics with "a scoped thread panicked" after joining the rest.

## Sharing state: `Arc<Mutex<T>>` and `Arc<RwLock<T>>` done properly

Sometimes threads need the same state for their whole lives: a cache, a registry, configuration that changes. `Arc` gives shared ownership (a plain `&` with scoped threads) and a `Mutex` or `RwLock` guards the inside. Unlike Python's `threading.Lock` beside a dict, a Rust lock owns its data: it is reachable only through the guard `lock()` returns, so "forgot to take the lock" does not compile. Three habits matter.

**The guard is the critical section: keep its scope small and visible.** The lock is released when the guard drops. Do slow work (formatting, hashing, I/O) outside it. A guard can also hide in a temporary, and temporaries in a `match` scrutinee live until the end of the `match`:

```rust
use std::collections::HashMap;
use std::sync::Mutex;

fn load(key: &str) -> String {
    format!("value of {key}") // stands in for a database read
}

fn get(cache: &Mutex<HashMap<String, String>>, key: &str) -> String {
    match cache.lock().unwrap().get(key) {
        Some(v) => v.clone(),
        None => {
            let v = load(key);
            cache.lock().unwrap().insert(key.to_string(), v.clone()); // locks again
            v
        }
    }
}

fn main() {
    let cache = Mutex::new(HashMap::new());
    println!("{}", get(&cache, "plan:pro"));
}
```

It compiles and prints nothing: run under `timeout 5`, it exited with status 124, hung on its own thread. The guard from the scrutinee is still alive in the `None` arm, and `Mutex::lock` documents that locking a mutex the current thread already holds "will not return" (it may panic or deadlock). The same shape written as `if let ... else` works in edition 2024, which drops the scrutinee's temporaries before the `else` block (the Edition Guide, "`if let` temporary scope"); built as edition 2021 it hangs too. No clippy lint warned about the held guard on clippy 0.1.98, even with the pedantic and nursery groups on; pedantic's `single_match_else` suggests rewriting the `match` as `if let`, which in edition 2024 happens to fix it. Bind the result first (`let hit = cache.lock().unwrap().get(key).cloned();`) and the guard dies at the semicolon.

**Prefer `Mutex` until measurements say `RwLock`.** An `RwLock` pays when reads are long and frequent and writes rare. Its fairness is not portable: the documentation says its priority policy "is dependent on the underlying operating system's implementation", so a thread that takes a read lock twice can deadlock behind a queued writer. For reads that are a hash lookup, a `Mutex` is usually as fast.

**Decide what poisoning means for each lock.** A panic while holding a `std::sync::Mutex` poisons it, and every later `lock()` returns `Err`; the errors-as-values lesson traces the half-done transfer this protects. The documented convention is to unwrap, spreading the panic so no thread sees a broken invariant; recover with `PoisonError::into_inner` only for data you can validate or rebuild. Cheapest of all: keep code that can panic out of critical sections.

## Atomics: what `Ordering` means for a service engineer

For a single integer or flag, a lock is overkill. The four-threads-to-four-million measurement, on this machine:

| Four threads each add 1, a million times | ns per increment | Final count |
|---|---|---|
| `Mutex<u64>` | 27 | 4,000,000 |
| `AtomicU64::fetch_add(1, SeqCst)` | 5.0 to 5.5 | 4,000,000 |
| `AtomicU64::fetch_add(1, Relaxed)` | 5.0 to 5.5 | 4,000,000 |
| `load`, then `store(v + 1)` | 8.7 to 14.5 | 1,010,922 to 1,975,175 |
| Count in a local, one `fetch_add` per thread at the end | 0.1 | 4,000,000 |

Three lessons are in that table. A read-modify-write (`fetch_add`, `compare_exchange`, `fetch_update`) is one indivisible operation; a `load` then a `store` is two, and an update landing between them is lost, which is how that row lost half or more of its increments without any `unsafe`. Shared counters are contended even when atomic, so the cheapest counter is a local one. And the `Ordering` did not change the cost.

An ordering does not make the operation more or less atomic; it says what *other* memory the operation synchronises (the standard library uses C++20's definitions). At the level a service needs:

- **`Relaxed`**: atomic, nothing more. Right for a counter nothing else depends on: requests served, bytes sent, the rejected count in the first exercise.
- **`Release` store, `Acquire` load that sees it**: everything written before the store is visible after the load. This is how a flag *publishes* data; in application code `OnceLock`, a `Mutex` or a channel does it for you.
- **`SeqCst`**: all `SeqCst` operations form one order every thread agrees on. The safe choice when unsure; on x86 the read-modify-write costs the same either way (one `lock`-prefixed instruction).

What atomics cannot do matters more: two atomics are not one transaction. A `capacity_left` and a `booked` counter updated separately can each be right and together wrong; an invariant over two values needs a lock around both. For more: the Rustonomicon's "Atomics" chapter, the `std::sync::atomic` documentation, Mara Bos's *Rust Atomics and Locks* (2023), and the systems lesson on [atomics and lock-free](/learn/systems/concurrency/atomics-and-lock-free).

## Message passing: `mpsc` and crossbeam

The other way is not to share: send values, and ownership with them, to the thread that works on them. `std::sync::mpsc` is multi-producer, single-consumer. `channel()` is unbounded; `sync_channel(n)` blocks senders when `n` messages are queued (`0` is a rendezvous). A receiving loop ends when every `Sender` is dropped, which is the classic hang:

```rust
use std::sync::mpsc;
use std::thread;

fn checksum(file: &str) -> u64 {
    file.bytes().map(u64::from).sum() // stands in for reading and hashing a file
}

fn main() {
    let files = ["a.csv", "b.csv", "c.csv", "d.csv"];
    let (tx, rx) = mpsc::sync_channel::<(String, u64)>(16); // bounded: senders block when 16 are queued
    thread::scope(|s| {
        for chunk in files.chunks(2) {
            let tx = tx.clone(); // one Sender per producer
            s.spawn(move || {
                for f in chunk {
                    tx.send((f.to_string(), checksum(f)))
                        .expect("the receiver outlives the scope");
                }
            }); // this producer's Sender is dropped here
        }
        drop(tx); // the original Sender: without this line the loop below never ends
        for (file, sum) in rx {
            println!("{file}: {sum}");
        }
    });
}
```

```text
a.csv: 475
b.csv: 476
c.csv: 477
d.csv: 478
```

Without `drop(tx)` it printed the four lines and hung until `timeout` killed it (status 124): the original sender kept the channel open. (Order between producers can vary.)

The standard channel's limits are one consumer and no waiting on several channels at once. The ecosystem's answer is `crossbeam-channel` (0.5.17): multi-consumer channels and a `select!` macro. Since Rust 1.67 `std::sync::mpsc` is built on crossbeam-channel's implementation (the 1.67.0 release announcement, "std::sync::mpsc implementation updated"), so the choice is about features, not quality; a `std::sync::mpmc` is on nightly (tracking issue #126840). This lesson uses only `std`. Async code uses Tokio's channels, covered in [shared state in async](/learn/rust/concurrency-and-async/shared-state-in-async) and [backpressure and blocking](/learn/rust/concurrency-and-async/backpressure-and-blocking).

## Share memory or send messages: the Rust version of the choice

Go's proverb is "Don't communicate by sharing memory, share memory by communicating"; The Rust Programming Language quotes it in "Transfer Data Between Threads with Message Passing", then teaches mutexes in "Shared-State Concurrency". In Go the proverb carries a safety argument: a forgotten mutex is a data race only the race detector might find ([sharing memory safely](/learn/go/concurrency/sharing-memory-safely) in the Go track). In Rust that argument is gone: a lock owns its data, a channel moves ownership, and the compiler checks both.

So choose by ownership and by who needs the result, not by safety:

| The work looks like | Use | Because |
|---|---|---|
| Split, compute, combine | Scoped threads returning values, or rayon | Each part has one owner; the result flows back through `join` |
| A pipeline: stage A produces, stage B consumes | A bounded channel | Ownership of each item moves; the bound is backpressure |
| Long-lived state many threads read and update | `Mutex` or `RwLock` around the state | The state has no single owner; the invariant lives under one lock |
| One counter or flag, nothing depending on it | An atomic | One indivisible operation, no lock |
| State with one natural owner, many requesters | A thread or task that owns it, plus a channel of requests (an actor) | Serialises access without a lock; see [actors, channels and CSP](/learn/systems/concurrency/actors-channels-and-csp) |

The Go wiki's page "Use a sync.Mutex or a channel?" lands in the same place: channels for passing ownership, distributing work and async results; mutexes for caches and state. Rust adds the first row, which Go rarely uses: because scoped threads can borrow, returning the result is often simpler than either.

## What the compiler does not catch

`Send` and `Sync` rule out data races: unsynchronised access to the same memory with at least one write. They say nothing about the order of correctly synchronised operations. Two classes of bug survive, and both compile without a warning.

**Deadlock from lock ordering.** Two transfers in opposite directions, each taking its source account's lock and then the destination's:

```rust
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

struct Account {
    balance: Mutex<i64>,
}

fn transfer(from: &Account, to: &Account, amount: i64) {
    let mut a = from.balance.lock().unwrap();
    thread::sleep(Duration::from_millis(10)); // widen the window; a real one is a log call or a page fault
    let mut b = to.balance.lock().unwrap();
    *a -= amount;
    *b += amount;
}

fn main() {
    let alice = Account {
        balance: Mutex::new(100),
    };
    let bob = Account {
        balance: Mutex::new(100),
    };
    thread::scope(|s| {
        s.spawn(|| transfer(&alice, &bob, 10));
        s.spawn(|| transfer(&bob, &alice, 20));
    });
    println!("done"); // never printed
}
```

Under `timeout 5` it printed nothing and exited with status 124, at 0% CPU: each thread holds one account and waits for the other. The fix is a global order (lock the smaller account id first, whichever way the money moves) or one lock for both. The [deadlock](/learn/systems/concurrency/deadlock) lesson covers the four conditions and detection.

```viz
{"type": "concurrency", "algorithm": "deadlock", "threads": 2,
 "title": "Two transfers, two locks, opposite order",
 "caption": "Each thread holds one account's lock and waits for the other's. Locking in a fixed order (by account id) breaks the cycle."}
```

**Check-then-act across critical sections.** A venue books guests up to its capacity and waitlists the rest. Each line takes a lock, so there is no data race:

```rust
pub struct Venue {
    capacity: usize,
    booked: Mutex<Vec<u64>>,
    waitlist: Mutex<Vec<u32>>,
}

impl Venue {
    /// Books `guest` if there is room, and waitlists them otherwise.
    pub fn book(&self, guest: u32) -> bool {
        if self.booked.lock().unwrap().len() >= self.capacity {
            self.waitlist.lock().unwrap().push(guest);
            return false;
        }
        let ticket = issue_ticket(guest); // a microsecond of work between check and act
        self.booked.lock().unwrap().push(ticket);
        true
    }
}
```

Eight threads booking 1,000 guests each into 100 places, five runs per program, twice:

```text
run 1: capacity 100, booked 102, waitlisted 7898
run 2: capacity 100, booked 103, waitlisted 7897
run 3: capacity 100, booked 101, waitlisted 7899
run 4: capacity 100, booked 103, waitlisted 7897
run 5: capacity 100, booked 102, waitlisted 7898
```

Several threads saw 99 bookings, released the lock, issued a ticket, and all booked. The invariant ("at most `capacity` booked, every guest in exactly one list") spans two locks and two critical sections. Without the microsecond of work in the gap, the same code overbooked once in ten runs: rare enough to pass every test. The fix puts everything the invariant mentions under one lock, with the check and the act in one critical section:

```rust
struct Bookings {
    booked: Vec<u64>,
    waitlist: Vec<u32>,
}

pub struct Venue {
    capacity: usize,
    state: Mutex<Bookings>, // one lock for everything the invariant mentions
}

impl Venue {
    /// Books `guest` if there is room, and waitlists them otherwise.
    pub fn book(&self, guest: u32) -> bool {
        let ticket = issue_ticket(guest); // slow and touches no shared state: before the lock
        let mut state = self.state.lock().unwrap();
        if state.booked.len() >= self.capacity {
            state.waitlist.push(guest);
            return false;
        }
        state.booked.push(ticket);
        true
    }
}
```

It booked exactly 100 in every run, at the price of tickets issued to guests who end up waitlisted. The rule, from [races, mutexes and invariants](/learn/systems/concurrency/races-mutexes-and-invariants): a lock protects an invariant, not a variable. The second exercise is this bug with an `.await` in the gap, where it is deterministic.

## Data parallelism with rayon

For "apply this to every element, in parallel", the answer is rayon: the iterator API with `par_` in front (`par_iter`, `par_chunks`, `par_sort`). `input.par_iter().map(f).collect()` is the scoped-thread function above in one line, in order.

Under it is a fixed pool of workers (one per logical CPU unless `RAYON_NUM_THREADS` or `ThreadPoolBuilder::num_threads` says otherwise) and one primitive, `rayon::join(a, b)`. Its documentation describes the work stealing: the caller runs `a` and advertises `b`; an idle worker may steal `b`; when `a` is done the caller runs `b` itself, or helps elsewhere while the thief finishes. A parallel iterator splits its input in halves recursively with `join`, so a busy machine runs nearly sequentially and an idle one spreads across every core. A hand-rolled pool reading a shared queue has none of that adaptivity, nor the panic propagation and nested parallelism, which is why you do not write one.

When does it pay? A CPU-bound map over `u64`s at several sizes, four threads for both parallel versions (`rayon` 1.12.0, best of five rounds):

| Elements | ~100 ns each: sequential | scoped threads | rayon | ~1 ns each: sequential | scoped threads | rayon |
|---|---|---|---|---|---|---|
| 100 | 8.3 µs | 236 µs | 197 µs | 0.1 µs | 239 µs | 206 µs |
| 1,000 | 84 µs | 261 µs | 133 µs | 1.1 µs | 239 µs | 197 µs |
| 3,000 | 252 µs | 307 µs | 179 µs | 3.2 µs | 239 µs | 201 µs |
| 10,000 | 859 µs | 464 µs | 322 µs | 10 µs | 231 µs | 141 µs |
| 100,000 | 8.6 ms | 2.4 ms | 2.3 ms | 90 µs | 271 µs | 151 µs |
| 1,000,000 | 84 ms | 21.7 ms | 21.4 ms | 855 µs | 635 µs | 383 µs |

The crossover is an amount of work, not a number of elements. Rayon lost whenever the sequential version took under about 100 µs (1,000 heavy elements, 100,000 light ones) and won from about 200 µs (3,000 heavy, 300,000 light). Below that the fixed cost dominates: a single `rayon::join` from outside the pool cost about 60 µs here, because it wakes sleeping workers and that is slow under WSL2; on bare metal the crossover moves, the shape does not. At the top both parallel versions reach 3.9 times on four threads.

One caveat from the opening: `par_split_whitespace().fold(HashMap::new, ...).reduce(HashMap::new, merge)` took 28 to 30 ms against 16.5 ms for scoped threads, because `fold` makes one accumulator per piece of work it splits off, and merging many 5,000-entry maps cost more than counting. Folding over 16 coarse chunks instead took 18 ms. When the accumulator is expensive, give rayon coarser pieces.

## Threads in a server

A Tokio service does not spawn a thread per request: the runtime runs many tasks on a few worker threads, as [the async mental model](/learn/rust/concurrency-and-async/the-async-mental-model) explains. Threads still appear in two places. Blocking work (a synchronous driver, file I/O, a password hash) goes to Tokio's blocking pool with `spawn_blocking`, covered in [backpressure and blocking](/learn/rust/concurrency-and-async/backpressure-and-blocking). CPU-heavy parallel work goes to rayon, but `par_iter` blocks its caller until done, so on a Tokio worker it stalls every task queued there: hand it over with `spawn_blocking` or `rayon::spawn` and a oneshot channel back. [Thread pools and work stealing](/learn/systems/concurrency/thread-pools-and-work-stealing) explains why both pools exist.

## What the community settled on, and where it still argues

The written consensus: The Rust Programming Language's chapter 16, "Fearless Concurrency", teaches `move` closures, channels, `Arc` with `Mutex`, then `Send` and `Sync`; the `Mutex` documentation ("Poisoning") recommends unwrapping `lock()`; the Rustonomicon's "Send and Sync" explains why hand-written impls are `unsafe`; rayon is the default for data parallelism.

Two arguments are live.

**Poisoning.** `parking_lot`'s `Mutex` lists "No poisoning" among its differences from the standard one, and the standard library now carries a non-poisoning `std::sync::nonpoison` module on nightly (tracking issue #134645), so the default is openly questioned. The old speed argument for `parking_lot` is weaker: since Rust 1.62 the standard locks on Linux are futex-based (the 1.62.0 release announcement, "Thinner, faster mutexes on Linux"), and `Mutex::new` has been `const` since 1.63.

**Channels or locks by default.** Some teams port Go's proverb literally and build everything from threads exchanging messages; others note that in Rust the safety argument is gone and a channel design scatters one piece of state across message types. The Book teaches both without ranking them.

This course's position: return values from scoped threads first; a lock around an invariant when state is truly shared; an atomic with `Relaxed` for an independent counter and `SeqCst` when anything else depends on it; a bounded channel for pipelines; rayon for data parallelism; never `unsafe impl Send` or `Sync` outside a crate whose purpose is a synchronisation primitive.

## When to break the rule

- **A thread that outlives its caller** (a flusher, a file watcher): `thread::spawn` with owned data. Keep its handle and give it a way to stop.
- **A hot counter**: when even a `Relaxed` `fetch_add` shows in a profile, keep per-thread counts and sum on read.
- **A measured lock bottleneck with a reviewed lock-free structure available** (crossbeam's queues): use the crate, not hand-written atomics.
- **`unsafe impl Send` for FFI**, wrapping a C handle the library documents as thread-safe, with a safety comment citing that documentation.

## How it fails in production

**Throughput stays flat, or falls, as cores are added.** Symptom: a service on a bigger instance serves no more requests; CPU is high but the work done is not. Diagnosis: a profile (`perf top`, a flame graph) shows time in futex calls under `Mutex::lock` on one global `Arc<Mutex<HashMap<..>>>`: the opening's shape at service scale. Fix: shrink the critical section, shard the map by key hash across several locks, or restructure so each thread owns its part and results are merged.

**The process hangs at 0% CPU.** Symptom: health checks time out, nothing is logged, CPU is idle. Diagnosis: `gdb -p <pid>` and `thread apply all bt` show two or more threads parked in `futex_wait` under `Mutex::lock`, each holding a lock the other wants. Fix: one documented lock order (by id, by address, by a fixed hierarchy), or fewer locks; and a test that exercises opposite-direction operations concurrently.

**An invariant breaks only under load.** Symptom: oversold inventory, a negative balance, a duplicate id, a few times a week. Diagnosis: there is no data race to find; reading the code for every place a value is checked under one lock and acted on under another finds it, and `loom` (from the Tokio project, a tool that runs a test under every interleaving the C11 memory model allows) can reproduce it in a test. Fix: one critical section for the check and the act, or an atomic read-modify-write (`compare_exchange`, `fetch_update`) when the state is a single integer.

**Every request fails after one panic.** Symptom: a single panic, then every request touching one component fails until restart. Diagnosis: a poisoned `std::sync::Mutex` and `lock().unwrap()` everywhere; the errors lesson traces it. Fix: the bug first, then a deliberate recovery policy for that lock.

## What a reviewer flags

- **`unsafe impl Send` or `unsafe impl Sync` in application code.** Replace the field that is not thread-safe: `Rc` with `Arc`, `RefCell` with `Mutex` or `RwLock`, `Cell<integer>` with an atomic.
- **`.clone()` or `.to_vec()` of input to satisfy `thread::spawn`.** Use `thread::scope` and borrow.
- **`Arc<Mutex<Vec<T>>>` or `Arc<Mutex<HashMap<..>>>` that threads write results into.** Return each thread's result from its closure and combine after `join`.
- **A lock taken per item inside a hot loop.** Accumulate locally and take the lock once.
- **A `match` or `if let` (edition 2021) on `x.lock().unwrap()...`.** Bind the result first so the guard dies at the semicolon.
- **A check under one lock and an act under another.** One critical section around the invariant.
- **Two locks taken in an order that depends on the arguments.** A fixed order, documented next to the struct.
- **`load` followed by `store` on an atomic.** `fetch_add`, `fetch_update` or `compare_exchange`.
- **`par_iter` on a few hundred cheap items, or inside an async handler.** Measure first; move it off the Tokio worker.

## Exercises

The exercise sandbox has no operating-system threads, so these exercises test the two judgements that do not need them: whether a type is honestly `Send + Sync`, checked at compile time, and whether a check and its act are one critical section, checked on Tokio's single-threaded runtime, where the interleaving that loses money is the same on every run.

```exercise
id: earn-send-and-sync
title: "Make it idiomatic: earn Send and Sync instead of asserting them"
prompt: |
  `RateLimiter` is shared by every request handler: each handler holds a clone, and all clones
  share one set of per-client counts and one rejection total. It was ported from Python with
  `Rc<RefCell<_>>` and `Rc<Cell<_>>`. When the server needed it to cross threads, the compiler
  refused, and someone added `unsafe impl Send` and `unsafe impl Sync`. Every test passes,
  including one that moves a clone into a spawned task, because single-threaded tests cannot
  show the data race those two lines allow.

  Make the type thread-safe by construction: replace each field with the standard-library type
  that is `Send + Sync` for the job it does, and delete the `unsafe impl`s. The rejection total
  is an independent counter, so a reviewer expects an atomic with the ordering a counter needs,
  not a lock around an integer.

  Done when the tests still pass and no `unsafe impl` and no `Mutex` around a bare integer is
  left in your file.
languages: [rust]
starter:
  rust: |
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::rc::Rc;

    /// Allows each client at most `limit` requests per window. Every request
    /// handler holds a clone; all clones share one set of counts.
    #[derive(Clone)]
    pub struct RateLimiter {
        limit: u32,
        counts: Rc<RefCell<HashMap<String, u32>>>,
        rejected: Rc<Cell<u64>>,
    }

    // The server needs a limiter it can hand to every task, and the compiler said
    // `Rc` cannot be sent between threads. These two lines made it stop saying so.
    unsafe impl Send for RateLimiter {}
    unsafe impl Sync for RateLimiter {}

    impl RateLimiter {
        pub fn new(limit: u32) -> Self {
            RateLimiter {
                limit,
                counts: Rc::new(RefCell::new(HashMap::new())),
                rejected: Rc::new(Cell::new(0)),
            }
        }

        /// Counts a request from `client` and says whether it is allowed.
        pub fn check(&self, client: &str) -> bool {
            let mut counts = self.counts.borrow_mut();
            let used = counts.entry(client.to_string()).or_insert(0);
            if *used >= self.limit {
                self.rejected.set(self.rejected.get() + 1);
                return false;
            }
            *used += 1;
            true
        }

        /// Starts a new window: every client's count goes back to zero.
        pub fn reset(&self) {
            self.counts.borrow_mut().clear();
        }

        /// Requests rejected since the limiter was created, across all windows.
        pub fn rejected(&self) -> u64 {
            self.rejected.get()
        }
    }
test_file:
  rust: |
    use exercise::*;

    fn assert_send_sync<T: Send + Sync + 'static>() {}

    #[test]
    fn the_limiter_is_send_and_sync() {
        // Compiles only if every field is safe to send and to share.
        assert_send_sync::<RateLimiter>();
    }

    #[test]
    fn allows_up_to_the_limit_then_rejects() {
        let limiter = RateLimiter::new(2);
        let got: Vec<bool> = (0..3).map(|_| limiter.check("10.0.0.1")).collect();
        assert_eq!(
            got,
            [true, true, false],
            "a limit of 2 allows two requests, then rejects"
        );
        assert_eq!(limiter.rejected(), 1, "one request was rejected");
    }

    #[test]
    fn clients_are_counted_separately() {
        let limiter = RateLimiter::new(1);
        assert!(
            limiter.check("10.0.0.1"),
            "first request from .1 should pass"
        );
        assert!(
            limiter.check("10.0.0.2"),
            "first request from .2 should pass"
        );
        assert!(
            !limiter.check("10.0.0.1"),
            "second request from .1 should be rejected"
        );
    }

    #[test]
    fn clones_share_one_set_of_counts() {
        let a = RateLimiter::new(1);
        let b = a.clone();
        assert!(a.check("10.0.0.1"), "first request should pass");
        assert!(
            !b.check("10.0.0.1"),
            "a clone must see the count the original recorded"
        );
        assert_eq!(
            a.rejected(),
            1,
            "the original must see the rejection its clone recorded"
        );
    }

    #[test]
    fn separate_limiters_do_not_share_counts() {
        let a = RateLimiter::new(1);
        let b = RateLimiter::new(1);
        assert!(
            a.check("10.0.0.1"),
            "first request to limiter a should pass"
        );
        assert!(
            b.check("10.0.0.1"),
            "limiter b has its own counts, so this should pass"
        );
    }

    #[test]
    fn reset_starts_a_new_window_and_keeps_the_rejection_total() {
        let limiter = RateLimiter::new(1);
        limiter.check("10.0.0.1");
        limiter.check("10.0.0.1");
        limiter.reset();
        assert!(
            limiter.check("10.0.0.1"),
            "after reset the client should be allowed again"
        );
        assert_eq!(
            limiter.rejected(),
            1,
            "the rejection total survives a reset"
        );
    }

    #[tokio::test]
    async fn a_clone_can_move_into_a_spawned_task() {
        let limiter = RateLimiter::new(1);
        let for_task = limiter.clone();
        let allowed = tokio::spawn(async move { for_task.check("10.0.0.1") })
            .await
            .expect("the task should not panic");
        assert!(allowed, "the task's request should pass");
        assert!(
            !limiter.check("10.0.0.1"),
            "the spawned task's request must count"
        );
    }
forbid:
  - pattern: 'unsafe\s+impl'
    message: "An `unsafe impl Send`/`Sync` is a proof you write by hand; for `Rc` and `RefCell` it is false. Make every field thread-safe and let the compiler derive both traits."
  - pattern: '\bMutex\s*<\s*[ui](?:8|16|32|64|128|size)\s*>'
    message: "A counter nothing else depends on is an atomic (`AtomicU64` with `Ordering::Relaxed`), not a lock around an integer."
hints:
  - "Delete the two `unsafe impl` lines first and read the errors: which fields cannot be *sent*, and which cannot be *shared*?"
  - "`Rc` becomes `Arc`. What goes inside the `Arc` must be `Sync` too: `RefCell` becomes `Mutex` (or `RwLock`), and `Cell<u64>` becomes `AtomicU64`."
  - "`fetch_add(1, Ordering::Relaxed)` and `load(Ordering::Relaxed)` are enough for a total that no other memory depends on."
time_limit_ms: 3000
```

```exercise
id: check-and-debit-together
title: "Fix it: a withdrawal that checks the balance under one lock and debits under another"
prompt: |
  `Account::withdraw` reads the balance under the lock, calls the fraud service (50 ms), then
  takes the lock again and debits. Each step is correctly locked, and two requests that arrive
  together can still both spend the same money: run the tests and read what the balance became.
  This is the overbooked venue from the lesson, with an `.await` in the gap where the venue had
  a microsecond of work.

  Fix it so that the balance can never go below zero, the loser of a race gets `Insufficient`
  with the balance the winner left, and fraud checks for different requests still run at the
  same time instead of queueing behind a lock. Keep `std::sync::Mutex`.

  Done when the tests pass.
languages: [rust]
starter:
  rust: |
    use std::sync::Mutex;
    use std::time::Duration;

    #[derive(Debug, PartialEq, Eq)]
    pub enum WithdrawError {
        Insufficient { balance: i64, requested: i64 },
        Declined,
    }

    /// Asks the fraud service about a withdrawal. Takes 50 ms; approves
    /// anything up to 10,000.
    pub async fn fraud_check(amount: i64) -> bool {
        tokio::time::sleep(Duration::from_millis(50)).await;
        amount <= 10_000
    }

    pub struct Account {
        balance: Mutex<i64>,
    }

    impl Account {
        pub fn new(balance: i64) -> Self {
            Account {
                balance: Mutex::new(balance),
            }
        }

        pub fn balance(&self) -> i64 {
            *self.balance.lock().unwrap()
        }

        /// Takes `amount` out of the account and returns the new balance.
        /// The balance must never go below zero.
        pub async fn withdraw(&self, amount: i64) -> Result<i64, WithdrawError> {
            let balance = *self.balance.lock().unwrap();
            if balance < amount {
                return Err(WithdrawError::Insufficient {
                    balance,
                    requested: amount,
                });
            }
            if !fraud_check(amount).await {
                return Err(WithdrawError::Declined);
            }
            let mut balance = self.balance.lock().unwrap();
            *balance -= amount;
            Ok(*balance)
        }
    }
test_file:
  rust: |
    use exercise::*;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time::Instant;

    // Each test runs on Tokio's current-thread runtime with time paused: the
    // 50 ms fraud check takes no real time, and tasks interleave the same way
    // on every run.

    /// Starts `withdraw(amount)` as its own task, the way two concurrent
    /// requests would run in a server.
    fn spawn_withdraw(
        account: &Arc<Account>,
        amount: i64,
    ) -> tokio::task::JoinHandle<Result<i64, WithdrawError>> {
        let account = Arc::clone(account);
        tokio::spawn(async move { account.withdraw(amount).await })
    }

    #[tokio::test(start_paused = true)]
    async fn a_withdrawal_returns_the_new_balance() {
        let account = Account::new(100);
        assert_eq!(account.withdraw(30).await, Ok(70));
        assert_eq!(account.balance(), 70);
    }

    #[tokio::test(start_paused = true)]
    async fn asking_for_too_much_reports_both_numbers_and_takes_nothing() {
        let account = Account::new(100);
        assert_eq!(
            account.withdraw(150).await,
            Err(WithdrawError::Insufficient {
                balance: 100,
                requested: 150
            })
        );
        assert_eq!(account.balance(), 100);
    }

    #[tokio::test(start_paused = true)]
    async fn a_declined_withdrawal_takes_nothing() {
        let account = Account::new(50_000);
        assert_eq!(account.withdraw(20_000).await, Err(WithdrawError::Declined));
        assert_eq!(account.balance(), 50_000);
    }

    #[tokio::test(start_paused = true)]
    async fn two_concurrent_withdrawals_cannot_both_spend_the_same_money() {
        let account = Arc::new(Account::new(100));
        let first = spawn_withdraw(&account, 80);
        let second = spawn_withdraw(&account, 80);
        let results = [first.await.unwrap(), second.await.unwrap()];
        let succeeded = results.iter().filter(|r| r.is_ok()).count();
        assert_eq!(
            succeeded, 1,
            "two withdrawals of 80 from 100: exactly one should succeed, got {results:?}"
        );
        assert!(
            results.contains(&Err(WithdrawError::Insufficient {
                balance: 20,
                requested: 80
            })),
            "the other should see the balance the first one left (20), got {results:?}"
        );
        assert_eq!(account.balance(), 20, "balance after one withdrawal of 80");
    }

    #[tokio::test(start_paused = true)]
    async fn the_balance_never_goes_below_zero() {
        let account = Arc::new(Account::new(100));
        let handles: Vec<_> = (0..10).map(|_| spawn_withdraw(&account, 30)).collect();
        let mut succeeded = 0;
        for handle in handles {
            if handle.await.unwrap().is_ok() {
                succeeded += 1;
            }
        }
        assert_eq!(
            account.balance(),
            10,
            "ten withdrawals of 30 from 100 should leave 10"
        );
        assert_eq!(succeeded, 3, "only three withdrawals of 30 fit in 100");
    }

    #[tokio::test(start_paused = true)]
    async fn fraud_checks_for_different_requests_run_at_the_same_time() {
        let account = Arc::new(Account::new(1_000));
        let start = Instant::now();
        let handles: Vec<_> = (0..4).map(|_| spawn_withdraw(&account, 10)).collect();
        for handle in handles {
            handle.await.unwrap().unwrap();
        }
        assert_eq!(
            start.elapsed(),
            Duration::from_millis(50),
            "four 50 ms fraud checks should overlap, not queue behind a lock"
        );
    }
hints:
  - "Trace the failing test: both tasks read 100, both pass the check, both wait 50 ms for the fraud service, then both debit. Which value did the second debit trust?"
  - "The check and the debit must be one critical section. The slow call does not depend on the balance, so it can happen first, with no lock held."
  - "Holding a `std::sync::MutexGuard` across the `.await` does not compile here (the tests spawn the future, which must be `Send`), and holding an async lock across it would serialise every fraud check."
time_limit_ms: 3000
```

## Senior signals

- You read `Send` as "may move to another thread" and `Sync` as "`&T` may be used from several", derive either one for a type from its fields, and know why `Rc`, `RefCell`, `Cell`, raw pointers and `MutexGuard` lack them.
- You treat `unsafe impl Send` or `Sync` in application code as a false proof, and fix the field instead.
- You reach for `thread::scope` when work is split and joined, and keep `thread::spawn` with owned data for threads that genuinely outlive their caller.
- You choose between returning results, a lock, an atomic and a channel by who owns the data and who needs the result, not by a proverb, because in Rust all four are race-free.
- You draw a lock around an invariant, and can spot a check and an act in different critical sections.
- You use `Relaxed` for independent counters, `SeqCst` when unsure, and you know that no ordering turns two atomics into one transaction.
- You know a lock-order deadlock and a check-then-act race both compile cleanly, and you name a fixed lock order and `loom` as the defences.
- You can say, with a measurement, below how much work rayon loses, and why a hand-rolled thread pool loses to work stealing.

## Check yourself

```quiz
- q: |-
    What happens when you build this?

    ```rust fails
    use std::sync::Mutex;
    use std::thread;

    fn main() {
        let seen = Mutex::new(Vec::new());
        thread::scope(|s| {
            for id in 0..4 {
                s.spawn(|| seen.lock().unwrap().push(id));
            }
        });
        println!("{:?}", seen.into_inner().unwrap().len());
    }
    ```
  options: ["It compiles and prints `4`", "It fails: the closure borrows `id`, which dies with each iteration", "It fails: scoped threads still require `'static` closures", "It fails: `Mutex<Vec<i32>>` is not `Sync`, so it cannot be shared"]
  answer: 1
  explanation: >-
    rustc reports E0373: the closure may outlive the current function, but it borrows `id`, which is owned by the current function. Without move, a closure captures every variable by reference, and the loop variable does not live as long as the scope's threads. Mutex<Vec<i32>> is Sync because Vec<i32> is Send, and scoped threads exist precisely so that closures need not be 'static. The fix is `let seen = &seen;` before the loop and a `move` closure, which moves both the reference and the id.
- q: |-
    Four threads each run this loop a million times on a shared `AtomicU64` that starts at 0. What is the final value, roughly?

    ```rust
    use std::sync::atomic::{AtomicU64, Ordering};

    pub fn bump(a: &AtomicU64) {
        for _ in 0..1_000_000 {
            let v = a.load(Ordering::SeqCst);
            a.store(v + 1, Ordering::SeqCst);
        }
    }
    ```
  options: ["Exactly 4,000,000, because `SeqCst` orders every access", "Exactly 1,000,000, because the stores overwrite each other", "It does not compile without a `Mutex` around the atomic", "Well below 4,000,000, and different on every run"]
  answer: 3
  explanation: >-
    Each load and each store is atomic, but the pair is two operations, and a store based on a stale load erases every increment another thread made in between. Measured with four threads, the totals were between about 1.0 and 2.0 million and different on every run. The ordering decides what other memory is synchronised, not whether two operations become one; fetch_add(1, ...) is the single read-modify-write that counts correctly. The code compiles: it is a logic race, not a data race.
- q: >-
    Which of these types is `Send` but not `Sync`?
  options: ["`Arc<Mutex<u32>>`", "`MutexGuard<'static, u32>`", "`Rc<u32>`", "`Cell<u32>`"]
  answer: 3
  explanation: >-
    A Cell can move to another thread whole, since only one thread then has it, but Cell::set mutates through &self with no synchronisation, so &Cell must not be shared. Rc is neither, because cloning a shared Rc updates a non-atomic count. MutexGuard is the reverse case: Sync when the data is Sync, but not Send, because some platforms require the locking thread to unlock. Arc<Mutex<u32>> is both.
- q: |-
    What does this program print?

    ```rust
    use std::thread;

    fn main() {
        let data = vec![1, 2, 3];
        thread::scope(|s| {
            s.spawn(|| println!("sum {}", data.iter().sum::<i32>()));
            s.spawn(|| println!("fourth {}", data[3]));
        });
        println!("after scope");
    }
    ```
  options: ["`sum 6`, the panic message, then `after scope`", "`sum 6` and the panic message; then main panics too", "Only the panic message: the panic stops the first thread too", "It does not compile, because `data[3]` is out of bounds"]
  answer: 1
  explanation: >-
    The panicking thread ends alone; the other thread runs to completion. thread::scope joins every thread it spawned, and because one of them panicked and was not joined by hand, scope itself panics with "a scoped thread panicked", so "after scope" is never printed and the process exits with status 101. To handle the failure instead, keep the handle and call join(), which returns the payload as Err. Indexing is checked at run time, not compile time.
- q: |-
    Reviewing this function, which change do you ask for?

    ```rust
    pub fn checksums(files: &[String]) -> Vec<u64> {
        let out = Arc::new(Mutex::new(Vec::new()));
        thread::scope(|s| {
            for f in files {
                let out = Arc::clone(&out);
                s.spawn(move || out.lock().unwrap().push(checksum(f)));
            }
        });
        Arc::try_unwrap(out).unwrap().into_inner().unwrap()
    }
    ```
  options: ["Send results down an unbounded `mpsc` channel instead of the lock", "Return each checksum from its closure and collect from the handles", "Wrap each push in `catch_unwind` so one bad file cannot poison it", "Swap the `Mutex` for an `RwLock`, so threads can push together"]
  answer: 1
  explanation: >-
    Each checksum has one owner, the thread that computed it, and the caller needs all of them at the end, so the result should flow back through join: collect the ScopedJoinHandles, then map join over them. That removes the Arc (a scoped thread can borrow), the lock and the three unwraps, and it keeps the results in the order of the files, which the pushes did not. An RwLock does not let writers in together. A channel would work but still loses the order and adds a receiver loop. catch_unwind treats the symptom of a design that should not share.
```
