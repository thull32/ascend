---
slug: shared-ownership-and-interior-mutability
title: "Shared ownership and interior mutability: Rc, Arc, the cells and the Arc<Mutex<everything>> smell"
description: Tell real shared ownership from the feeling of it, price Rc and Arc and locks on this machine, break cycles with Weak, treat a RefCell panic as a design bug, initialise globals once, give each piece of state the least powerful sharing it needs, and see why application state is where Arc belongs.
minutes: 45
difficulty: hard
tags: [rust, rc, arc, refcell, mutex, interior-mutability, weak, send-sync, languages]
---
A Python web service keeps its state on one object, and one lock keeps the threads from trampling it:

```python
import threading
from collections import deque


class App:
    def __init__(self, config, sessions):
        self.config = config
        self.sessions = sessions
        self.requests = 0
        self.recent = deque(maxlen=config.recent_limit)
        self.lock = threading.Lock()

    def handle(self, token, path):
        with self.lock:
            self.requests += 1
            user = self.sessions.get(token, "anonymous")
            self.recent.append(f"{user} {path}")
            return f"{self.config.site_name} served {path} to {user}"
```

The port puts the same object behind the same lock. Rust's `Mutex` owns its data, so the state moves inside it, and `Arc` lets every worker thread hold it. It compiles, it is free of data races, and it is the most common shape of first-year Rust service code:

```rust
// The habit: one lock around everything the service touches.
pub struct State {
    pub config: Config,
    pub sessions: HashMap<String, String>,
    pub requests: u64,
    pub recent: VecDeque<String>,
}

pub fn handle(state: &Arc<Mutex<State>>, token: &str, path: &str) -> String {
    let mut s = state.lock().unwrap();
    s.requests += 1;
    let user = s.sessions.get(token).cloned().unwrap_or_else(|| "anonymous".to_string());
    s.recent.push_back(format!("{user} {path}"));
    if s.recent.len() > s.config.recent_limit {
        s.recent.pop_front();
    }
    format!("{} served {path} to {user}", s.config.site_name)
}
```

A reviewer's comments:

1. **The configuration never changes, yet every read of it takes the lock.** Data that nobody writes needs no lock at all.
2. **A counter is behind a mutex.** That is what atomics are for.
3. **Unrelated state shares one lock.** A session lookup waits for a log append, and every field added to `State` next year joins the same queue.
4. **Work happens under the lock.** Both `format!` calls allocate while every other request waits.
5. **The type no longer says anything.** `Arc<Mutex<State>>` tells a reader that anything may change anything at any time, which is the Python object graph rebuilt with a lock in place of the GIL. The borrow checker, which would have told you who changes what, has been switched off for the whole service.

## The idiom: the least powerful sharing each piece needs

```rust
// The idiom: each field gets the least powerful sharing it needs.
pub struct App {
    config: Config,                            // never changes: no lock
    sessions: RwLock<HashMap<String, String>>, // read on every request, written at login
    requests: AtomicU64,                       // a counter is an atomic
    recent: Mutex<VecDeque<String>>,           // the one thing every request writes
}

impl App {
    pub fn handle(&self, token: &str, path: &str) -> String {
        self.requests.fetch_add(1, Ordering::Relaxed);
        let user = self.sessions.read().unwrap().get(token).cloned();
        let user = user.unwrap_or_else(|| "anonymous".to_string());
        let line = format!("{user} {path}"); // built before the lock is taken
        {
            let mut recent = self.recent.lock().unwrap();
            recent.push_back(line);
            if recent.len() > self.config.recent_limit {
                recent.pop_front();
            }
        }
        format!("{} served {path} to {user}", self.config.site_name)
    }
}
```

The whole `App` is shared as one `Arc<App>`, and the methods take `&self`. Each field's type now states its sharing policy: plain for immutable, an atomic for a counter, a reader-writer lock for read-mostly data, a mutex for the one thing every request writes, held only for the push. Measured with `rustc 1.98.1 -O` on a 32-thread Ryzen 9 9950X3D under WSL2, three runs of 200,000 requests per thread:

| Per request, wall clock in each thread | 1 thread | 8 threads |
|---|---|---|
| One `Arc<Mutex<State>>` | 103–107 ns | 3.9–5.5 µs |
| Narrow locks (`App` above) | 109–127 ns | 1.5–2.8 µs |
| The same, without the per-request write to `recent` | 63–64 ns | 0.92–0.98 µs |

On one thread the narrow version is no faster: an uncontended lock costs nanoseconds either way. With eight threads it halves the cost, and the third row shows what is left: every request still *writes* something shared (the atomic counter, the `RwLock`'s reader count, the `recent` queue), and each shared write bounces a cache line between cores. Narrowing locks treats the symptom. The cure is to share less, and the strongest version of that is data nobody writes, which the same benchmark measures in isolation: eight threads looking keys up in a 1,024-entry `HashMap` took 5.6 ns per lookup through a plain `Arc<HashMap>`, 190 ns through `Arc<RwLock<HashMap>>` and 480 to 510 ns through `Arc<Mutex<HashMap>>`.

## One owner is the default; when do you need more?

The question to ask before reaching for `Rc` or `Arc` is whether there is a single component whose lifetime covers every use of the data. If there is, that component owns it, and everyone else borrows: a function that needs the data for the length of a call takes `&T` or `&mut T`, and [the first lesson of this module](/learn/rust/ownership-in-practice/from-python-to-ownership) rewrites a whole tracker that way. It *feels* like sharing when two parts of the code look at the same value, but if both looks happen inside one call tree, that is borrowing.

Shared ownership is real when the holders' lifetimes are independent and decided at run time:

- **Callbacks and closures that are stored**: a router's handlers, an event bus's subscribers, a UI's widgets. Each closure must own what it captures, and several capture the same state.
- **Threads and tasks**: `thread::spawn` and `tokio::spawn` require `'static`, so a spawned task cannot borrow from its spawner; if several tasks need the same data, they share ownership of it.
- **Values handed out and kept**: a cache that returns entries the caller may hold after eviction, a connection pool's shared configuration.
- **Graphs whose nodes are held from several places**, where no single structure can own them all (when one can, [an index arena](/learn/rust/ownership-in-practice/structs-that-hold-borrows) is usually better).

## `Rc` and `Arc`: what the count costs

`Rc<T>` puts `T` in a heap allocation next to two counters, strong and weak. `Rc::clone` increments the strong count and returns another pointer to the same allocation; dropping an `Rc` decrements it, and the last one frees the value. `Arc<T>` is the same with atomic counters, which is what makes it safe to clone and drop from several threads at once. The atomic is the whole difference in cost:

| Measured, best of five rounds of 20 million | Per operation |
|---|---|
| Pass a `&Vec<u64>` to a function | 0.27 ns |
| `Rc::clone` and drop | 0.60 ns |
| `Arc::clone` and drop, one thread | 7.3 ns |
| `Arc::clone` and drop, the same `Arc` from 2 threads | 32 ns |
| … from 4 threads | 68 ns |
| … from 8 threads | 140 ns |

The single-threaded `Arc` pays for two locked read-modify-write instructions, about 7 ns. When several cores clone the *same* `Arc`, each increment must take the cache line holding the count away from another core, and the cost grows with the number of cores fighting over it. One clone per request is nothing beside a network round trip; one clone per item in a hot loop over shared data is a scalability bug. Inside a loop, borrow from the `Arc` (`&*shared`) instead of cloning it.

### `Rc::clone(&x)`, and the lint that enforces it

The Rust Programming Language, in "Rc<T>, the Reference-Counted Smart Pointer", says Rust's convention is to write `Rc::clone(&a)` rather than `a.clone()`, and the standard library's `std::rc` documentation ("Cloning references") calls `Rc::clone(&from)` the most idiomatic form because it shows that a reference is being created, not the content copied. With `x.clone()`, a reviewer cannot tell a counter bump from a deep copy without knowing `x`'s type. Clippy's `clone_on_ref_ptr` (restriction group, allowed by default) enforces the convention:

```rust
pub fn handles(config: &Rc<Config>) -> (Rc<Config>, Rc<Config>) {
    let a = config.clone();
    let b = Rc::clone(config);
    (a, b)
}
```

```text
warning: using `.clone()` on a ref-counted pointer
  --> examples/lints.rs:10:13
   |
10 |     let a = config.clone();
   |             ^^^^^^^^^^^^^^ help: try: `std::rc::Rc::<Config>::clone(config)`
   |
   = note: requested on the command line with `-W clippy::clone-on-ref-ptr`
```

The same `std::rc` page notes that some people prefer method-call syntax, and the lint is off by default for that reason. This course turns it on: in a codebase where `.clone()` is supposed to be a visible cost, the cheap clones should look different from the expensive ones ([the clone budget](/learn/rust/ownership-in-practice/the-clone-budget) builds on this).

## `Weak`: back-references and cycles

Reference counting frees a value when its count reaches zero, so two values that hold strong references to each other never reach zero. Safe Rust permits this: a leak is not a memory-safety violation. A team that holds its members, and members that point back at their team:

```rust
use std::cell::RefCell;
use std::rc::{Rc, Weak};

struct Team {
    name: String,
    members: RefCell<Vec<Rc<Member>>>,
}

struct Member {
    name: String,
    team: RefCell<Option<Rc<Team>>>, // a strong back-reference: the bug
}

impl Drop for Team {
    fn drop(&mut self) {
        println!("dropping team {}", self.name);
    }
}

fn main() {
    let team = Rc::new(Team {
        name: "payments".to_string(),
        members: RefCell::new(Vec::new()),
    });
    let ana = Rc::new(Member {
        name: "ana".to_string(),
        team: RefCell::new(None),
    });
    *ana.team.borrow_mut() = Some(Rc::clone(&team));
    team.members.borrow_mut().push(Rc::clone(&ana));
    println!("{} joined {}", ana.name, team.name);

    let weak: Weak<Team> = Rc::downgrade(&team);
    println!("strong = {}, weak = {}", Rc::strong_count(&team), Rc::weak_count(&team));
    drop(team);
    drop(ana);
    println!("after dropping both handles: team alive = {}", weak.upgrade().is_some());
    println!("strong = {}", weak.strong_count());
}
```

```text
ana joined payments
strong = 2, weak = 1
after dropping both handles: team alive = true
strong = 1
```

"dropping team payments" never prints. Trace the counts: the team starts at strong 1 (`team`), and the member's back-reference makes it 2. Dropping `team` takes it to 1, and that last count is held by `ana`'s back-reference, inside a member that the team itself keeps alive. Nothing outside the pair points at either, and both stay allocated until the process exits. The `Weak` made for observation is the diagnostic: `strong_count` on a value you expected to be gone tells you something still owns it.

The fix is to decide the direction of ownership. The team owns its members; a member only *refers* to its team, with a `Weak`, which does not keep the value alive and must be upgraded to an `Rc` (an `Option`, `None` once the team is gone) before use:

```rust
use std::cell::RefCell;
use std::rc::{Rc, Weak};

struct Team {
    name: String,
    members: RefCell<Vec<Rc<Member>>>,
}

struct Member {
    name: String,
    team: Weak<Team>, // the parent owns the child; the child only refers back
}

impl Drop for Team {
    fn drop(&mut self) {
        println!("dropping team {}", self.name);
    }
}

fn main() {
    let team = Rc::new(Team {
        name: "payments".to_string(),
        members: RefCell::new(Vec::new()),
    });
    let ana = Rc::new(Member {
        name: "ana".to_string(),
        team: Rc::downgrade(&team),
    });
    team.members.borrow_mut().push(Rc::clone(&ana));

    if let Some(t) = ana.team.upgrade() {
        println!("{} is in {}", ana.name, t.name);
    }
    println!("strong = {}, weak = {}", Rc::strong_count(&team), Rc::weak_count(&team));
    drop(team);
    println!("ana's team after the team is dropped: {:?}", ana.team.upgrade().map(|t| t.name.clone()));
}
```

```text
ana is in payments
strong = 1, weak = 1
dropping team payments
ana's team after the team is dropped: None
```

The rule from The Rust Programming Language's "Reference Cycles Can Leak Memory" is the one to apply in review: parent to child is `Rc`, child to parent is `Weak`, and any other cycle needs someone to say which edge does not own.

```viz
{"type": "memory", "algorithm": "reference-counting", "lang": "rust",
 "title": "Rc counts, a cycle, and Weak",
 "caption": "Counts rise on clone and fall on drop; the value is freed when the strong count reaches zero. The cycle at the end never gets there, which is what Weak is for."}
```

## Interior mutability: the borrow rules, checked elsewhere

Shared ownership gives you `&T`, never `&mut T`, because several owners may be reading. To change shared data you need *interior mutability*: types that allow mutation through `&T` by enforcing "many readers or one writer" somewhere other than the compiler. The standard library's `std::cell` documentation, in "When to choose interior mutability", says plainly that inherited mutability (`&mut`) is preferred and interior mutability is something of a last resort. Each type moves the check to a different place:

| Type | Where the rule is enforced | What a violation does | Use for |
|---|---|---|---|
| `Cell<T>` | Nowhere needed: you can only copy values in and out, never borrow inside | Cannot happen | `Copy` values: counters, flags, single-threaded |
| `RefCell<T>` | A borrow counter checked at run time by `borrow()` and `borrow_mut()` | Panic | Non-`Copy` data, single-threaded |
| `Mutex<T>` | The lock: one guard at a time | Blocks; relocking on the same thread never returns | Data written by several threads |
| `RwLock<T>` | The lock: many read guards or one write guard | Blocks | Read-mostly data, long reads |
| Atomics (`AtomicU64`, `AtomicBool`) | The CPU's atomic instructions | Cannot happen | Counters and flags across threads |
| `OnceCell<T>`, `OnceLock<T>` | Set at most once | `set` returns `Err` | Lazily filled or set-at-start-up values |
| `LazyCell<T>`, `LazyLock<T>` | Initialised by a closure on first access | Cannot happen | Globals computed on first use |

`OnceCell` and `OnceLock` were stabilised in Rust 1.70, `LazyCell` and `LazyLock` in 1.80; before that, the `once_cell` and `lazy_static` crates filled the gap, and clippy's `non_std_lazy_statics` (pedantic) flags a lazy static that `LazyLock` could replace.

### A `RefCell` panic is a design bug

`RefCell` keeps a counter: the number of live `Ref` guards, or a marker for one live `RefMut`. `borrow()` and `borrow_mut()` check it, and the guards update it when they drop. A violation that the compiler would have rejected statically becomes a panic at run time. The classic way to hit it is re-entrancy: a method holds a borrow while it calls out to code that comes back in. A cache whose loader may consult the cache:

```rust
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Default)]
pub struct Cache {
    entries: RefCell<HashMap<String, String>>,
    misses: RefCell<Vec<String>>,
}

impl Cache {
    /// Returns the cached value, computing and storing it on a miss.
    pub fn get_or_load(&self, key: &str, load: impl Fn(&Cache, &str) -> String) -> String {
        let mut entries = self.entries.borrow_mut();
        if let Some(v) = entries.get(key) {
            return v.clone();
        }
        self.misses.borrow_mut().push(key.to_string());
        let value = load(self, key);
        entries.insert(key.to_string(), value.clone());
        value
    }
}

fn main() {
    let cache = Cache::default();
    let user = cache.get_or_load("user:7", |_, _| "ana".to_string());
    println!("{user}");
    // A loader that consults the cache for something it depends on.
    let greeting = cache.get_or_load("greeting:7", |c, _| {
        format!("hello, {}", c.get_or_load("user:7", |_, _| unreachable!()))
    });
    println!("{greeting}");
}
```

```text
ana

thread 'main' (4183385) panicked at examples/refcell_panic.rs:13:40:
RefCell already borrowed
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

Trace the counter on `entries`:

| Step | Code | `entries` flag |
|---|---|---|
| 1 | outer `get_or_load("greeting:7")`: `borrow_mut()` | writer |
| 2 | miss; `load(self, key)` runs the closure | writer (still held by `entries` in the outer frame) |
| 3 | inner `get_or_load("user:7")`: `borrow_mut()` | already a writer: **panic** |

Two things about the report matter in practice. The location is the *second* borrow, line 13 in the inner call, because `borrow_mut` is `#[track_caller]`; the borrow that is still alive is further up the stack, and only a backtrace shows it. And the bug is in the design, not the moment: the outer frame held a mutable borrow across a call to code it did not control. `try_borrow_mut` exists, and using it here would turn the panic into a silently skipped lookup. Handling the error is the wrong fix; the right one ends the borrow before calling out:

```rust
    pub fn get_or_load(&self, key: &str, load: impl Fn(&Cache, &str) -> String) -> String {
        if let Some(v) = self.entries.borrow().get(key) {
            return v.clone();
        } // the shared borrow ends here
        self.misses.borrow_mut().push(key.to_string());
        let value = load(self, key); // no borrow of `entries` is alive during the call
        self.entries.borrow_mut().insert(key.to_string(), value.clone());
        value
    }
```

The rule for reviewing `RefCell` code: no `Ref` or `RefMut` alive across a call to a closure, a trait object, or any method that might reach the same cell. Keep each borrow inside one expression or one small block. The same rule, applied to a `Mutex`, is what prevents deadlocks, and clippy's `await_holding_refcell_ref` (suspicious, on by default) catches the async version, a `RefCell` guard held across `.await`.

### Initialise once

Globals in Rust are `static`, and a `static` is shared by every thread, so mutating one needs the same machinery:

```rust
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, OnceLock};
use std::thread;

/// Set once, from `main`, after the configuration has been read.
static SITE_NAME: OnceLock<String> = OnceLock::new();

/// Built on first use, by whichever thread gets there first.
static COUNTRY_NAMES: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    println!("building the country table");
    HashMap::from([("FR", "France"), ("JP", "Japan")])
});

/// A counter needs no lock at all.
static REQUESTS: AtomicU64 = AtomicU64::new(0);

fn handle(country: &str) -> String {
    REQUESTS.fetch_add(1, Ordering::Relaxed);
    let site = SITE_NAME.get().expect("main should set SITE_NAME before serving");
    let name = COUNTRY_NAMES.get(country).unwrap_or(&"unknown");
    format!("{site}: {name}")
}

fn main() {
    SITE_NAME.set("shop".to_string()).expect("SITE_NAME should be set once");
    println!("second set refused: {}", SITE_NAME.set("other".to_string()).is_err());
    thread::scope(|s| {
        for code in ["FR", "JP", "FR", "DE"] {
            s.spawn(move || handle(code));
        }
    });
    println!("{}", handle("JP"));
    println!("requests = {}", REQUESTS.load(Ordering::Relaxed));
}
```

```text
second set refused: true
building the country table
shop: Japan
requests = 5
```

Four threads raced to the table; one built it, the others waited, and it was built once. `LazyLock` is right for a value computable from nothing (a compiled regex, a lookup table). `OnceLock` is right when the value comes from start-up (configuration), and an `expect` documents the ordering it relies on. Prefer passing configuration down through application state to either: a global is hidden input to every function that reads it, and tests cannot give two cases two different values.

## The combinations, and what each one says

| Type | It says |
|---|---|
| `Arc<T>` | Shared across threads, and **nobody mutates it**. The most underused combination: configuration, a curriculum, a routing table, compiled templates |
| `Rc<T>` | The same on one thread (callbacks, UI trees) |
| `Rc<Cell<T>>` | A shared `Copy` value on one thread: a counter several closures bump |
| `Rc<RefCell<T>>` | Shared, mutated, one thread, with run-time borrow checks: the last resort for graph-like single-threaded state |
| `Arc<AtomicU64>` | A shared counter or flag across threads |
| `Arc<Mutex<T>>` | Shared and written by several threads, with an invariant that spans `T`'s fields |
| `Arc<RwLock<T>>` | Read far more than written, and reads long enough for parallel readers to pay off |
| `Arc<RwLock<Arc<T>>>` | An immutable snapshot that is occasionally replaced: readers clone the inner `Arc` and drop the lock at once |
| `Arc<RefCell<T>>` | A bug: it is neither `Send` nor `Sync`, so the `Arc` buys nothing over `Rc`; clippy's `arc_with_non_send_sync` (suspicious, on by default) says so |

## `Send` and `Sync`, in one table

`Send` means a value may move to another thread; `Sync` means `&T` may be shared between threads. Each line was checked with the pinned compiler, with `T = u8`:

| Type | `Send` | `Sync` | Why |
|---|---|---|---|
| `Rc<T>`, `Weak<T>` (from `rc`) | no | no | Non-atomic counts: two threads cloning at once would corrupt them |
| `Arc<T>` | if `T: Send + Sync` | if `T: Send + Sync` | Atomic counts; `T` is reachable from every clone |
| `Cell<T>`, `RefCell<T>`, `OnceCell<T>` | if `T: Send` | no | Their checks are not thread-safe, so they may move but not be shared |
| `Mutex<T>` | if `T: Send` | if `T: Send` | The lock makes sharing safe |
| `RwLock<T>` | if `T: Send` | if `T: Send + Sync` | Readers share `&T` concurrently |
| `OnceLock<T>`, `LazyLock<T>`, atomics | yes (for `Send` contents) | yes (for `Send + Sync` contents) | Synchronised initialisation, atomic access |
| `MutexGuard<'_, T>`, `Ref<'_, T>` | no | `MutexGuard` yes, `Ref` no | A mutex must be unlocked by the thread that locked it on some platforms |

The concurrency module's [fearless concurrency lesson](/learn/rust/concurrency-and-async/fearless-concurrency-for-real) works through the errors these produce and how to read them.

## The `Arc<Mutex<everything>>` smell, and what a reviewer suggests instead

Wrapping all state in one `Arc<Mutex<_>>` rebuilds Python's shared object graph and trades the borrow checker's compile-time guarantees for two run-time failure modes: contention (measured above) and deadlock. The `Mutex::lock` documentation says that locking a mutex on a thread that already holds it is unspecified, except that the call will not return: it may deadlock or panic. Two locks taken in different orders on two threads deadlock for certain, eventually. The alternatives a reviewer offers, in the order to try them:

1. **Pass `&mut` down.** If one component owns the state for the duration of the work, it lends it. Most `Arc<Mutex<_>>` in libraries and CLIs is this case.
2. **One owner, and messages.** Give the state to one task or thread and let others send it requests over a channel: an *actor*. No lock exists to hold or to order. The [shared state in async](/learn/rust/concurrency-and-async/shared-state-in-async) lesson builds actors and prices them: about 200 ns per request and reply on this machine, against nanoseconds for an uncontended lock, so they suit state with real logic, not a counter.
3. **Make the shared state immutable and swap it.** Configuration, price lists and feature flags change rarely and are read constantly. Readers take a snapshot; a reload builds a new value and replaces the pointer:

```rust
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::thread;

pub struct Prices {
    pub version: u32,
    pub cents: HashMap<String, u64>,
}

/// Readers take the current snapshot; a reload publishes a new one.
pub struct PriceBook {
    current: RwLock<Arc<Prices>>,
}

impl PriceBook {
    pub fn snapshot(&self) -> Arc<Prices> {
        Arc::clone(&self.current.read().unwrap()) // the lock is held for one clone
    }

    pub fn publish(&self, next: Prices) {
        let next = Arc::new(next); // built outside the lock
        *self.current.write().unwrap() = next;
    }
}

fn prices(version: u32, mug: u64) -> Prices {
    Prices {
        version,
        cents: HashMap::from([("mug".to_string(), mug)]),
    }
}

fn main() {
    let book = Arc::new(PriceBook {
        current: RwLock::new(Arc::new(prices(1, 900))),
    });
    let during_request = book.snapshot(); // a request starts with version 1

    let reloader = Arc::clone(&book);
    thread::spawn(move || reloader.publish(prices(2, 1100)))
        .join()
        .unwrap();

    println!(
        "request in flight: v{} mug={}",
        during_request.version, during_request.cents["mug"]
    );
    let next = book.snapshot();
    println!("next request: v{} mug={}", next.version, next.cents["mug"]);
    println!("snapshots alive of v1: {}", Arc::strong_count(&during_request));
}
```

```text
request in flight: v1 mug=900
next request: v2 mug=1100
snapshots alive of v1: 1
```

The request that started before the reload keeps a consistent version 1 for its whole life, and version 1 is freed when the last request holding it finishes. The `arc-swap` crate (`ArcSwap`) does the same replacement without a lock, for read paths hot enough that the `RwLock`'s reader count shows up in a profile.

4. **Narrow the lock to the field that needs it**, as `App` did: an atomic for the counter, no lock for the configuration, a lock only around the data with an invariant. Build values before taking the lock and hold it for the mutation alone.

## Application state: where `Arc` belongs

A web service is the legitimate home of shared ownership: every request handler runs on some worker thread, for an unpredictable time, and needs the same services. This app's `AppState` (`crates/api/src/state.rs`) is the pattern. It derives `Clone`, and the comment at the top of the file says why that is cheap: every field is an `Arc` or a pool handle. Read-only data is a bare `Arc` with no lock: `config: Arc<Config>`, `curriculum: Arc<Curriculum>`, and `content_etag: Arc<str>`. Each service is a small struct holding its own clones of those handles (`ProgressService` holds the database pool and an `Arc<Curriculum>`), so cloning the state per request bumps a few counters and allocates nothing. There is no `Mutex<AppState>`. The one lock in the services is in `AudioService`: an `Arc<RwLock<…>>` around a cached `Arc<Manifest>` and the time it was fetched, which is the snapshot pattern above, and it takes the write lock only after the network fetch has finished, not across it. The [shared state in async](/learn/rust/concurrency-and-async/shared-state-in-async) lesson reviews that function as part of its own argument.

## What the community settled on, and where it still argues

Settled: one owner by default and shared ownership only for independent lifetimes; `Weak` for back-references; `RefCell` as a last resort on one thread; immutable data behind a bare `Arc`; no locks held across calls into unknown code or across `.await` with `std::sync::Mutex` (clippy's `await_holding_lock`, suspicious, on by default).

Argued:

- **`Rc::clone(&x)` or `x.clone()`.** The Book and the `std::rc` docs prefer the first; plenty of well-known crates write the second, and `clone_on_ref_ptr` is off by default. This course turns the lint on, for the reason above.
- **`Mutex` or `RwLock` for read-mostly data.** An `RwLock` reader still writes the lock's reader count, so for short reads it often scales no better than a mutex (190 ns against 480 ns here at eight threads, and 5.6 ns with no lock at all). Many teams default to `Mutex` and change only on a measurement; the snapshot pattern usually beats both.
- **Locks or actors.** Rust's channels make actors cheap to write, and some teams use them for all shared mutable state. Others find an actor per counter absurd. This course's position: a lock for a small invariant that fits in one critical section, an actor for state with real behaviour or I/O, and immutable snapshots for everything read-mostly.

## When to break the rule

- **A single-threaded GUI, game or interpreter.** Widgets, entities and environments genuinely share mutable state through callbacks; `Rc<RefCell<_>>` is idiomatic there, with the discipline of short borrows.
- **Prototypes.** `Arc<Mutex<_>>` around a struct gets a concurrent prototype running in minutes. Before it ships, split the fields by how they are shared.
- **A lock that is never contended.** A mutex taken once a minute by a background job costs nanoseconds; narrowing it buys nothing but code.
- **Deliberate global state.** Metrics registries and logging are globals in almost every service, behind `OnceLock` or a crate's own synchronisation, because threading them through every function would cost more than it buys.

## How it fails in production

**Symptom: memory grows steadily under constant traffic and never falls; a heap profile shows the same node type accumulating.** Diagnosis: an `Rc` or `Arc` cycle (a parent and child pointing at each other, a callback capturing the object that stores it). Confirm with `strong_count` on an object that should be gone, as in the trace above. Fix: make one edge `Weak`; for callbacks, capture a `Weak` and upgrade inside.

**Symptom: a rarely used path panics with `RefCell already borrowed` or `RefCell already mutably borrowed`, at a line that looks innocent.** Diagnosis: re-entrancy. A guard is alive further up the stack while a callback, observer or recursive call reaches the same cell; run with `RUST_BACKTRACE=1` to find the frame that holds it. Fix: end every borrow before calling out, and add a test that exercises the re-entrant path, which is exactly what the first exercise does.

**Symptom: p99 latency rises as the instance gets more cores; CPU is high but throughput flat.** Diagnosis: contention on one lock or one shared counter; a profile shows time in the mutex's wait path or in atomic instructions. Fix: immutable snapshots for read-mostly data, narrow locks, per-thread or sharded counters for hot writes.

**Symptom: requests hang forever; the process is alive and idle; a thread dump (`gdb -p <pid>` then `thread apply all bt`) shows threads parked in `futex_wait` inside `Mutex::lock`.** Diagnosis: deadlock, from two locks taken in different orders or one lock taken twice on one thread through a callback. Fix: one lock per invariant, a documented order when two are unavoidable, and no calls into unknown code while a guard is alive.

## What a reviewer flags

- **`Arc<Mutex<State>>` around a whole struct.** Split it: immutable fields bare, counters atomic, locks around the invariants that need them.
- **A lock or `RefCell` around data nobody writes after start-up.** A bare `Arc<T>` or `Rc<T>`.
- **`Rc<RefCell<u64>>` or a `Mutex<bool>`.** `Cell`, or an atomic across threads (clippy's `mutex_atomic` and `mutex_integer`, restriction, find the second).
- **`x.clone()` on an `Rc` or `Arc`.** `Rc::clone(&x)`, enforced with `clone_on_ref_ptr`.
- **Strong references in both directions.** One of them is `Weak`.
- **A `Ref`, `RefMut` or `MutexGuard` alive across a callback, a trait-object call or `.await`.** End the borrow first.
- **`try_borrow` or `try_lock` used to dodge a conflict.** The conflict is the bug.
- **`Arc<RefCell<_>>`.** It cannot cross threads; it is `Rc<RefCell<_>>` with extra cost, or it wants a `Mutex`.

## Exercises

The exercise sandbox runs on one thread, so these use `Rc`, `Cell` and `RefCell`; the judgement is the same one you apply to `Arc` and the locks.

```exercise
id: reentrant-alerts
title: "Fix it: a low-stock alert that panics with `RefCell already borrowed`"
prompt: |
  `Store` runs every registered alert when a sale leaves two units or fewer. Alerts receive the
  store, and three tests register alerts that use it: one reads how much is left, one restocks,
  one does both. All three panic with `RefCell already borrowed` or `RefCell already mutably
  borrowed`. Find the borrow that is still alive when an alert runs, and restructure `sell` so
  that no borrow of the stock is held while alerts run.

  A sale that cannot be filled must still change nothing and run no alert. Keep the public API.
  Done when the tests pass and clippy is quiet, without `try_borrow` or `try_borrow_mut` (they
  would turn the panic into a silently skipped alert) and without `unsafe`.
languages: [rust]
starter:
  rust: |
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Alerts run when a sale leaves this many units or fewer.
    pub const LOW_STOCK: u32 = 2;

    type Alert = Box<dyn Fn(&Store, &str)>;

    /// A single-threaded store. Alerts receive the store itself, so they can
    /// read it or restock it.
    #[derive(Default)]
    pub struct Store {
        stock: RefCell<HashMap<String, u32>>,
        alerts: RefCell<Vec<Alert>>,
    }

    impl Store {
        pub fn restock(&self, sku: &str, units: u32) {
            *self.stock.borrow_mut().entry(sku.to_string()).or_insert(0) += units;
        }

        pub fn available(&self, sku: &str) -> u32 {
            self.stock.borrow().get(sku).copied().unwrap_or(0)
        }

        pub fn on_low_stock(&self, alert: impl Fn(&Store, &str) + 'static) {
            self.alerts.borrow_mut().push(Box::new(alert));
        }

        /// Sells `units` of `sku`. Returns `false`, and changes nothing, if the
        /// store does not have that many. Runs every alert when the sale leaves
        /// `LOW_STOCK` units or fewer.
        pub fn sell(&self, sku: &str, units: u32) -> bool {
            let mut stock = self.stock.borrow_mut();
            let Some(on_hand) = stock.get_mut(sku) else {
                return false;
            };
            if *on_hand < units {
                return false;
            }
            *on_hand -= units;
            if *on_hand <= LOW_STOCK {
                for alert in self.alerts.borrow().iter() {
                    alert(self, sku);
                }
            }
            true
        }
    }
test_file:
  rust: |
    use exercise::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    fn store() -> Store {
        let s = Store::default();
        s.restock("mug", 5);
        s
    }

    #[test]
    fn selling_takes_units_out_of_stock() {
        let s = store();
        assert!(s.sell("mug", 2));
        assert_eq!(s.available("mug"), 3);
    }

    #[test]
    fn a_sale_that_cannot_be_filled_changes_nothing() {
        let s = store();
        let fired = Rc::new(Cell::new(0));
        let f = Rc::clone(&fired);
        s.on_low_stock(move |_, _| f.set(f.get() + 1));
        assert!(!s.sell("mug", 9), "selling 9 of 5 should fail");
        assert!(!s.sell("lamp", 1), "an unknown sku should fail");
        assert_eq!(s.available("mug"), 5);
        assert_eq!(fired.get(), 0, "no alert should run for a failed sale");
    }

    #[test]
    fn alerts_run_once_per_sale_at_or_below_the_threshold() {
        let s = store();
        let fired = Rc::new(Cell::new(0));
        let f = Rc::clone(&fired);
        s.on_low_stock(move |_, _| f.set(f.get() + 1));
        assert!(s.sell("mug", 2)); // 3 left: above the threshold
        assert_eq!(fired.get(), 0);
        assert!(s.sell("mug", 1)); // 2 left
        assert!(s.sell("mug", 1)); // 1 left
        assert_eq!(fired.get(), 2);
    }

    #[test]
    fn an_alert_can_read_the_store() {
        let s = store();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&seen);
        s.on_low_stock(move |store, sku| {
            log.borrow_mut()
                .push(format!("{sku}: {} left", store.available(sku)));
        });
        assert!(s.sell("mug", 4));
        assert_eq!(*seen.borrow(), ["mug: 1 left"]);
    }

    #[test]
    fn an_alert_can_restock() {
        let s = store();
        s.on_low_stock(|store, sku| store.restock(sku, 10));
        assert!(s.sell("mug", 4));
        assert_eq!(
            s.available("mug"),
            11,
            "1 left after the sale, plus 10 restocked"
        );
    }

    #[test]
    fn every_alert_runs() {
        let s = store();
        let order = Rc::new(RefCell::new(Vec::new()));
        let (a, b) = (Rc::clone(&order), Rc::clone(&order));
        s.on_low_stock(move |_, _| a.borrow_mut().push("email"));
        s.on_low_stock(move |store, sku| {
            b.borrow_mut().push("reorder");
            store.restock(sku, 1);
        });
        assert!(s.sell("mug", 5));
        assert_eq!(*order.borrow(), ["email", "reorder"]);
        assert_eq!(s.available("mug"), 1);
    }
forbid:
  - pattern: '\btry_borrow'
    message: "The conflict is the bug: end the borrow before the alerts run instead of skipping the alert."
  - pattern: '\bunsafe\b'
    message: "No unsafe: a smaller borrow fixes this."
hints:
  - "The panic's location is the second borrow, inside `available` or `restock`. Which borrow of `stock` is still alive in `sell` when the loop over the alerts starts?"
  - "Compute what is left inside a block that owns the `borrow_mut()` guard, return the number from the block, and run the alerts after the block has ended."
time_limit_ms: 3000
```

```exercise
id: least-powerful-sharing
title: "Make it idiomatic: give each piece of shared state the least powerful type"
prompt: |
  The router's handlers are closures that share state, so `Rc` is the right tool: each closure
  owns a handle. But everything shared is an `Rc<RefCell<_>>`, and every handle is made with
  `.clone()`. The tests pass. The reviewer asks for three changes:

  - The settings are never changed after `new`: share them without a `RefCell`.
  - The hit counter is a `u64`: use the cell that copies values in and out and cannot panic.
  - Make every reference-count bump visible as one: `Rc::clone(&x)`, not `x.clone()`.

  The audit log is mutated in place and is not `Copy`, so it keeps its `RefCell`. Keep the public
  API and the tests green. Done when clippy is quiet with `clone_on_ref_ptr` added, no `RefCell`
  holds the settings or an integer, and nothing reaches for `Arc`, `Mutex`, `RwLock` or an atomic
  (this router lives on one thread).
languages: [rust]
starter:
  rust: |
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    /// Read once at start-up; never changed afterwards.
    pub struct Settings {
        pub site_name: String,
        pub greeting: String,
    }

    type Handler = Box<dyn Fn(&str) -> String>;

    /// A single-threaded router: each route is a closure that owns handles to
    /// the state it needs.
    pub struct Router {
        routes: HashMap<&'static str, Handler>,
        hits: Rc<RefCell<u64>>,
        audit: Rc<RefCell<Vec<String>>>,
    }

    impl Router {
        pub fn new(settings: Settings) -> Router {
            let settings = Rc::new(RefCell::new(settings));
            let hits = Rc::new(RefCell::new(0_u64));
            let audit = Rc::new(RefCell::new(Vec::new()));
            let mut routes: HashMap<&'static str, Handler> = HashMap::new();

            let (s, h) = (settings.clone(), hits.clone());
            routes.insert(
                "/hello",
                Box::new(move |user| {
                    *h.borrow_mut() += 1;
                    let s = s.borrow();
                    format!("{}, {user}. Welcome to {}.", s.greeting, s.site_name)
                }),
            );

            let (s, h, a) = (settings.clone(), hits.clone(), audit.clone());
            routes.insert(
                "/admin",
                Box::new(move |user| {
                    *h.borrow_mut() += 1;
                    a.borrow_mut().push(format!("admin opened by {user}"));
                    format!("{} admin", s.borrow().site_name)
                }),
            );

            let h = hits.clone();
            routes.insert(
                "/stats",
                Box::new(move |_| format!("{} requests", h.borrow())),
            );

            Router {
                routes,
                hits,
                audit,
            }
        }

        /// The response for `path`, or `None` for an unknown route.
        pub fn handle(&self, path: &str, user: &str) -> Option<String> {
            self.routes.get(path).map(|route| route(user))
        }

        /// Requests served by `/hello` and `/admin`.
        pub fn hits(&self) -> u64 {
            *self.hits.borrow()
        }

        pub fn audit_len(&self) -> usize {
            self.audit.borrow().len()
        }

        pub fn last_audit(&self) -> Option<String> {
            self.audit.borrow().last().cloned()
        }
    }
test_file:
  rust: |
    use exercise::*;

    fn router() -> Router {
        Router::new(Settings {
            site_name: "Ascend Shop".to_string(),
            greeting: "Hello".to_string(),
        })
    }

    #[test]
    fn hello_greets_the_user_with_the_settings() {
        let r = router();
        assert_eq!(
            r.handle("/hello", "ana").as_deref(),
            Some("Hello, ana. Welcome to Ascend Shop.")
        );
    }

    #[test]
    fn admin_records_who_opened_it() {
        let r = router();
        assert_eq!(
            r.handle("/admin", "bo").as_deref(),
            Some("Ascend Shop admin")
        );
        assert_eq!(r.audit_len(), 1);
        assert_eq!(r.last_audit().as_deref(), Some("admin opened by bo"));
    }

    #[test]
    fn hits_count_hello_and_admin_but_not_stats() {
        let r = router();
        r.handle("/hello", "ana");
        r.handle("/admin", "bo");
        r.handle("/stats", "cy");
        assert_eq!(r.hits(), 2);
    }

    #[test]
    fn stats_reports_the_shared_count() {
        let r = router();
        r.handle("/hello", "ana");
        r.handle("/hello", "bo");
        assert_eq!(r.handle("/stats", "cy").as_deref(), Some("2 requests"));
    }

    #[test]
    fn an_unknown_route_is_none() {
        let r = router();
        assert_eq!(r.handle("/missing", "ana"), None);
        assert_eq!(r.hits(), 0);
    }

    #[test]
    fn two_routers_do_not_share_state() {
        let (a, b) = (router(), router());
        a.handle("/admin", "ana");
        assert_eq!((a.hits(), b.hits()), (1, 0));
        assert_eq!((a.audit_len(), b.audit_len()), (1, 0));
    }
lints: [clippy::clone_on_ref_ptr]
forbid:
  - pattern: 'RefCell<\s*Settings|RefCell::new\(\s*settings\b'
    message: "The settings are never mutated: an `Rc<Settings>` shares them without run-time borrow checks."
  - pattern: 'RefCell<\s*(u8|u16|u32|u64|usize|i32|i64|bool)\s*>|RefCell::new\(\s*0'
    message: "A `Copy` counter belongs in a `Cell`: `get` and `set` cannot panic."
  - pattern: '\b(Mutex|RwLock|Arc)\b|\bAtomic'
    message: "This router lives on one thread: `Rc` and the cells are the right tools."
hints:
  - "`Rc::new(settings)` is enough when nobody mutates them; a closure reads `s.site_name` straight through the `Rc`."
  - "`Cell<u64>` has `get` and `set`: `h.set(h.get() + 1)`."
  - "Clippy's suggestion spells out the full type; `Rc::clone(&settings)` is the usual way to write it."
time_limit_ms: 3000
```

## Senior signals

- You ask whether one component's lifetime covers every use before reaching for `Rc` or `Arc`, and lend `&`/`&mut` when it does.
- You can price the options: a borrow is free, an `Rc` clone under a nanosecond, an `Arc` clone 7 ns alone and over 100 ns when eight cores fight over one count, and a lock held by eight threads hundreds of nanoseconds.
- You make back-references `Weak`, and diagnose a leak with `strong_count` rather than guessing.
- You read a `RefCell` panic as a re-entrancy bug in the design, find the live guard with a backtrace, and fix it by ending borrows before calling out, never with `try_borrow`.
- You pick the least powerful sharing type per field (bare `Arc` for immutable data, atomics for counters, a lock only around an invariant) and treat `Arc<Mutex<everything>>` as a review finding.
- You know the alternatives to a shared lock (pass `&mut`, one owner with messages, immutable snapshots swapped in) and when each pays.
- You can explain why this app's `AppState` is `Clone` and lock-free: shared, immutable handles to services that own their own state.

## Check yourself

```quiz
- q: |-
    What happens when you build and run this?

    ```rust
    use std::cell::RefCell;

    fn main() {
        let names = RefCell::new(vec!["ana".to_string()]);
        let first = names.borrow();
        names.borrow_mut().push("bo".to_string());
        println!("{}", first[0]);
    }
    ```
  options: ["It does not compile: E0502, a mutable borrow while a shared one is live", "It compiles, then deadlocks waiting for `first` to be released", "It prints `ana`, because `RefCell` lets both borrows coexist", "It compiles, then panics at the `borrow_mut` call at run time"]
  answer: 3
  explanation: >-
    borrow() and borrow_mut() both take &self, so the compiler sees two shared uses and accepts the program; the RefCell's run-time counter sees a live Ref when borrow_mut is called and panics ("RefCell already borrowed"). That is the trade interior mutability makes: the same rule, checked later. RefCell has no lock, so nothing waits; and it never lets a reader and a writer coexist.
- q: |-
    After both handles are dropped, what does the last line print?

    ```rust
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Node {
        next: RefCell<Option<Rc<Node>>>,
    }

    fn main() {
        let a = Rc::new(Node { next: RefCell::new(None) });
        let b = Rc::new(Node { next: RefCell::new(Some(Rc::clone(&a))) });
        *a.next.borrow_mut() = Some(Rc::clone(&b));
        let watch = Rc::downgrade(&a);
        drop(a);
        drop(b);
        println!("{}", watch.upgrade().is_some());
    }
    ```
  options: ["Nothing: the program panics when the second handle drops", "`false`: the cycle collector frees them at the end of `main`", "`false`: dropping both handles frees both nodes", "`true`: each node holds the other's last strong count"]
  answer: 3
  explanation: >-
    a and b point at each other with strong references, so after the two local handles are dropped each node still has a strong count of 1, held by the other. Rust has no cycle collector, unlike CPython, so both stay allocated: a leak, which is memory-safe and allowed. One of the two edges must be a Weak to break the cycle.
- q: |-
    A service shares its configuration like this, and nothing ever writes to it after start-up. What does a reviewer ask for?

    ```rust
    pub struct Config {
        pub database_url: String,
        pub allowed_origins: Vec<String>,
    }

    #[derive(Clone)]
    pub struct AppState {
        pub config: std::sync::Arc<std::sync::Mutex<Config>>,
    }
    ```
  options: ["An `Rc<Config>`, because the counter of an `Arc` is too expensive", "A bare `Arc<Config>`: data nobody writes needs no lock at all", "A `tokio::sync::Mutex`, since handlers are async functions", "An `RwLock` instead, so that handlers can read the configuration in parallel"]
  answer: 1
  explanation: >-
    Immutable data shared across threads needs only Arc: readers take &Config with no lock, which measured 5.6 ns per lookup at eight threads against hundreds of nanoseconds through a Mutex or RwLock. Rc is not Send, so the state could not be used by a multi-threaded server; an async mutex is for guards held across .await, and there is nothing to guard here.
- q: >-
    A handler locks a std::sync::Mutex, then, still holding the guard, calls a function that locks the same mutex again on the same thread. What does the standard library promise?
  options: ["Only that the second call does not return: it may deadlock or panic", "The second call returns at once with the guard the first call is holding", "The second lock succeeds, because the same thread already owns the lock", "The second call returns a PoisonError that the handler can recover from"]
  answer: 0
  explanation: >-
    The Mutex::lock documentation leaves relocking on the same thread unspecified except that the call will not return; it may deadlock or panic. std's Mutex is not re-entrant. Poisoning happens only when a thread panics while holding the guard. The fix is structural: never call code that may take the lock while a guard is alive.
- q: >-
    On this machine, Rc::clone plus drop measured 0.6 ns, Arc::clone plus drop 7.3 ns on one thread, and 140 ns per clone when eight threads cloned the same Arc. What explains the jump from 7.3 to 140 ns?
  options: ["Every core must own the counter's cache line to increment it, in turn", "Arc takes a lock around its counter once more than one thread holds it", "The operating system schedules the eight threads onto one core in turn", "Arc copies its value to each thread's cache on every clone it makes"]
  answer: 0
  explanation: >-
    An atomic increment needs exclusive ownership of the cache line holding the count, so with eight cores incrementing the same counter the line bounces between them and each operation waits for it. Arc uses atomic instructions, not a lock, and never copies the value; the threads ran on separate cores. The fix in hot loops is to borrow from one Arc instead of cloning it.
```
