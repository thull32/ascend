---
slug: the-clone-budget
title: "The clone budget: when clone is the right answer and how to find the ones that are not"
description: Price what clone does for String, Vec, HashMap, Rc, Arc, Arc<str> and Bytes on this machine, decide Copy against Clone for public types, tell a clone at an ownership boundary from a clone that hides a design problem, move out of &mut with mem::take and friends, and find accidental copies with clippy and a counting allocator.
minutes: 45
difficulty: medium
tags: [rust, clone, copy, clippy, allocation, mem-take, bytes, languages]
---
A notification service builds a daily digest per user. The Python is short and nobody has ever profiled it:

```python
def digest(user, events):
    lines = [f"{e.kind}: {e.title}" for e in events if e.user_id == user.id]
    return "\n".join(sorted(lines))
```

The first Rust version went through a few rounds with the borrow checker, and every round ended with a `.clone()` that made the error go away:

```rust
pub fn digest(user: User, events: &Vec<Event>) -> String {
    let mut lines: Vec<String> = Vec::new();
    for e in events.clone() {
        if e.user_id == user.id.clone() {
            lines.push(format!("{}: {}", e.kind.clone(), e.title.clone()));
        }
    }
    let mut sorted = lines.clone();
    sorted.sort();
    sorted.join("\n").to_string()
}
```

It is correct, and its tests pass. A reviewer goes through the copies, and they are not equal:

1. **`events.clone()` copies every event** (its `Vec`, and two `String`s per event) to iterate over them once. This is the expensive one.
2. **`user: User` by value** makes every caller give up its `User` or clone it, for a function that reads one `u64`.
3. **`user.id.clone()`** on a `u64` is a plain copy with a misleading name.
4. **`e.kind.clone()` and `e.title.clone()`** copy two strings so that `format!` can read them, which it could have done through a reference.
5. **`lines.clone()`** copies the whole list to sort the copy, then drops the original.
6. **`.to_string()` on the `String` that `join` returned** copies the result once more.

Measured with `rustc 1.98.1 -O` on a 32-thread Ryzen 9 9950X3D under WSL2, for 10,000 events of which 100 belong to the user, best of 20 calls: this version made 20,544 calls to the allocator and took 410 to 414 µs. The rewrite below made 240 and took 9 to 10 µs, 45 times faster with the same output. Almost all of the difference is the first item.

Now run clippy with the lints this lesson is about (output trimmed to the warnings and their suggestions):

```text
warning: this argument is passed by value, but not consumed in the function body
  --> examples/digest_lints.rs:14:21
   |
14 | pub fn digest(user: User, events: &Vec<Event>) -> String {
   |                     ^^^^

warning: redundant clone
  --> examples/digest_lints.rs:23:22
   |
23 |     sorted.join("\n").to_string()
   |                      ^^^^^^^^^^^^ help: remove this

warning: writing `&Vec` instead of `&[_]` involves a new object where a slice will do
  --> examples/digest_lints.rs:14:35
   |
help: change this to
   |
14 ~ pub fn digest(user: User, events: &[Event]) -> String {
15 |     let mut lines: Vec<String> = Vec::new();
16 ~     for e in events.to_owned() {

warning: using `clone` on type `u64` which implements the `Copy` trait
  --> examples/digest_lints.rs:17:25

warning: implicitly cloning a `String` by calling `to_string` on its dereferenced type
  --> examples/digest_lints.rs:23:5
```

Five warnings, and each is right. But none of them is about `events.clone()`, the copy that cost 97% of the allocations, and `ptr_arg`'s suggested fix keeps it, spelled `events.to_owned()`. `lines.clone()` and the two clones inside `format!` were not flagged either. Lints find shapes; a reviewer has to find costs. That is what this lesson is for.

## The idiom: copy what you keep, borrow what you read

```rust
pub fn digest_reviewed(user: &User, events: &[Event]) -> String {
    let mut lines: Vec<String> = events
        .iter()
        .filter(|e| e.user_id == user.id)
        .map(|e| format!("{}: {}", e.kind, e.title))
        .collect();
    lines.sort_unstable();
    lines.join("\n")
}
```

Every remaining allocation is one the function needs: a `String` per output line, the `Vec` that holds them, and the joined result the caller receives. The events are borrowed and filtered before anything is built from them, so the 9,900 events that do not match cost a comparison each. This is the module's theme in one function: `clone` is neither a sin nor free. It is a cost, and the reviewed version pays it exactly where a value has to outlive the data it came from.

## What `clone` costs

`Clone::clone` does whatever the type says a copy is. For the types you meet every day, that is one of three things, measured here (best of five rounds, three runs; a range is the spread across runs):

| Type | What `clone` does | 16 B / 10 entries | 1 KiB | 64 KiB / 1,000 entries |
|---|---|---|---|---|
| `String`, `Vec<u8>` | Allocate, then copy every byte | 7–13 ns | 10–20 ns | 520–560 ns |
| `HashMap<String, u64>` | Allocate a table, clone every key and value | 120 ns (10 entries) | | 16 µs (1,000 entries) |
| `Rc<T>` | Increment a counter | 0.4–0.6 ns, any size | | |
| `Arc<T>`, `Arc<str>` | Increment an atomic counter | 7.3 ns, any size | | |
| `bytes::Bytes` | Increment the shared buffer's atomic count (through a vtable) | 14 ns, any size | | |
| A 16-byte `Copy` tuple | Copy the bits | 0.36 ns | | |

Three facts to take from it. A deep copy of something small costs about what one allocation costs, 10 to 20 ns, which is why a few clones per request never show up in a profile. A deep copy grows with the data: a 64 KiB body costs half a microsecond, and a map of 1,000 strings costs 16 µs, which *will* show up if it happens per request. And a reference-counted handle costs the same at any size, which is what makes it a design choice rather than an optimisation trick (below). [Shared ownership and interior mutability](/learn/rust/ownership-in-practice/shared-ownership-and-interior-mutability) measured what happens to the atomic count when many cores clone the same `Arc` at once.

## `Copy` and `Clone`

The standard library's `Copy` documentation, in "What's the difference between `Copy` and `Clone`?", draws the line: copies happen implicitly, on every assignment and every pass by value, and are always a bitwise copy that you cannot customise; cloning is explicit, `x.clone()`, and runs whatever code the type's `Clone` implementation contains. `Copy` requires `Clone` as a supertrait, so a `Copy` type's `clone` simply returns `*self`.

A type can be `Copy` only if every field is `Copy` and the type has no `Drop` implementation. A `String` field rules it out, because two bitwise copies would both free the same buffer:

```rust fails
// Version 2 of a library type: it gained a currency code.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    pub cents: i64,
    pub currency: String,
}
```

```text
error[E0204]: the trait `Copy` cannot be implemented for this type
 --> examples/copy_v2.rs:3:12
  |
2 | #[derive(Debug, Clone, Copy, PartialEq)]
  |                        ---- in this derive macro expansion
3 | pub struct Price {
  |            ^^^^^
4 |     pub cents: i64,
5 |     pub currency: String,
  |     -------------------- this field does not implement `Copy`
```

When should you derive it? The same documentation answers in "When should my type be `Copy`?": generally, if it can be, it should, but implementing `Copy` is part of the type's public API, so if the type might stop being `Copy` later it can be prudent to leave it out now. The Rust API Guidelines' C-COMMON-TRAITS lists `Copy` first among the traits a type should implement eagerly, because a downstream crate cannot add it. The two pull in opposite directions only for public types that might grow. Here is why the caution matters. Version 1 of `Price` was `Copy`; a caller wrote ordinary code against it; version 2 adds the currency, drops `Copy`, and the caller stops compiling:

```rust fails
// Version 2 without `Copy`, and a caller written against version 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Price {
    pub cents: i64,
    pub currency: String,
}

fn with_tax(p: Price) -> Price {
    Price {
        cents: p.cents * 120 / 100,
        ..p
    }
}

fn main() {
    let list = Price {
        cents: 1000,
        currency: "EUR".to_string(),
    };
    let taxed = with_tax(list);
    println!("{list:?} -> {taxed:?}");
}
```

```text
error[E0382]: borrow of moved value: `list`
  --> examples/copy_caller.rs:21:16
   |
16 |     let list = Price {
   |         ---- move occurs because `list` has type `Price`, which does not implement the `Copy` trait
...
20 |     let taxed = with_tax(list);
   |                          ---- value moved here
21 |     println!("{list:?} -> {taxed:?}");
   |                ^^^^ value borrowed here after move
   |
note: consider changing this parameter type in function `with_tax` to borrow instead if owning the value isn't necessary
  --> examples/copy_caller.rs:8:16
   |
 8 | fn with_tax(p: Price) -> Price {
   |    --------    ^^^^^ this parameter takes ownership of the value
   |    |
   |    in this function
help: consider cloning the value if the performance cost is acceptable
   |
20 |     let taxed = with_tax(list.clone());
   |                              ++++++++
```

Every caller that relied on an implicit copy breaks, so removing `Copy` needs a major version. The policy this course recommends, which the [standard traits lesson](/learn/rust/traits-and-api-design/the-standard-traits) develops into a full derive policy: derive `Copy` freely on private types and on public types that are values by nature and will stay that way (an id newtype, a `Point`, a fieldless enum); leave it off public structs that model business data, which tend to grow a `String`. Two more limits. A large `Copy` type copies silently: a 512-byte struct passed by value is a 512-byte `memcpy` at every call, which clippy's `large_types_passed_by_value` (pedantic, threshold 256 bytes) reports. And `.clone()` on a `Copy` value is noise that clippy's `clone_on_copy` (on by default) removes.

Notice the last lines of that output. When a move breaks your code, rustc suggests a clone "if the performance cost is acceptable". It is often right that the cost is acceptable. The compiler cannot know, and neither can a reviewer who does not ask.

## When `clone` is the right answer

- **At an ownership boundary you chose.** Storing a value in a struct that outlives the input (the `Incident` in [structs that hold borrows](/learn/rust/ownership-in-practice/structs-that-hold-borrows)), moving it into a spawned task or thread, inserting it into a cache, returning it in a response. The copy is the point: two owners with independent lifetimes need two values. Write it where the boundary is, so a reader sees it.
- **Small or cheap-to-clone data, off the hot path.** A short `String` once per request costs about what one allocation costs. Restructuring a function to avoid it can cost more readability than it saves.
- **Handles designed to be cloned.** `Arc<T>`, `Rc<T>`, `Bytes`, a database pool, a `tokio::sync::mpsc::Sender`: their `clone` is a counter bump and is how they are meant to be shared.
- **Tests and prototypes.** Fixture data cloned into each test keeps tests independent.
- **To satisfy the borrow checker, as a first draft.** The Rust Programming Language says so in "The Trade-Offs of Using `clone`" (chapter 12.3): many Rustaceans avoid `clone` to fix ownership problems because of its run-time cost, but it is better to have a working program that is a bit inefficient than to over-optimise on a first pass, and the copies there are few and small. Take the permission, then examine each such clone once the code works: is this a boundary, or a borrow that ended in the wrong place?

## When a clone is a symptom

| Shape | What it usually means | The fix |
|---|---|---|
| `.clone()` inside a loop, on the collection being iterated or on a value that does not change | A borrow conflict was resolved by copying instead of restructuring | Iterate by reference; move the collection out with `mem::take` (below); hoist the clone out of the loop |
| `f(x.clone())` where `f` only reads | `f`'s signature takes ownership it does not need | Make `f` take `&T`, `&str` or `&[T]` ([borrowing in signatures](/learn/rust/ownership-in-practice/borrowing-in-signatures)) |
| `let o = order.clone(); o.total` | A whole struct copied to read one field | Read the field through the reference |
| `.to_string()`, `.to_owned()`, `.to_vec()`, `String::from(&s)`, `.into()` | The same copy, under another name | Ask the same question you would ask of `.clone()` |
| `.collect::<Vec<_>>()` followed by another loop over the result | An intermediate copy of every element | Keep the iterator chain ([iterators over indices](/learn/rust/ownership-in-practice/iterators-over-indices)) |
| `.iter().cloned().filter(…)` | Every element copied, then most thrown away | Filter first, clone the survivors; clippy's `iter_overeager_cloned` (perf, on by default) catches the common cases |
| Cloning a struct that holds state, then mutating the clone | A fork of state that was meant to be shared | Pass `&mut`, or share it deliberately behind `Arc` and a lock |

## Cheap clones as a design choice

When a value is immutable and many owners need it, make its *type* cheap to clone instead of auditing every clone:

```rust
use bytes::Bytes;
use std::sync::Arc;

fn main() {
    // An immutable string shared by many owners: one allocation, ever.
    let region: Arc<str> = Arc::from("payments-eu-west-1");
    let copy = Arc::clone(&region);
    println!("same buffer: {}", std::ptr::eq(region.as_ptr(), copy.as_ptr()));
    println!("Arc<str> {} bytes, String {} bytes", size_of::<Arc<str>>(), size_of::<String>());

    // A network buffer: clones and slices share the bytes.
    let request = Bytes::from(b"GET /orders HTTP/1.1\r\n".to_vec());
    let method = request.slice(0..3);
    let path = request.slice(4..11);
    println!(
        "{method:?} {path:?} share the buffer: {}",
        std::ptr::eq(request.as_ptr(), method.as_ptr())
    );
}
```

```text
same buffer: true
Arc<str> 16 bytes, String 24 bytes
b"GET" b"/orders" share the buffer: true
```

- **`Arc<str>` and `Arc<[T]>`** are immutable strings and slices with a reference count: 16 bytes on the stack (a pointer and a length), no capacity field, one allocation for the life of the value. They suit identifiers, tenant names, a tokenised document, any value created once and read by many. This app's `AppState` keeps its content ETag as an `Arc<str>`: computed once at start-up, read by every response. Clippy's `rc_buffer` (restriction) flags the less useful `Arc<String>` and `Rc<Vec<T>>`, which add a second pointer hop to reach the same data.
- **`bytes::Bytes`** is the network stack's version: `hyper`, `axum` and `tokio-util`'s codecs use it so that a request body can be cloned, sliced into header and payload, and handed to several tasks without copying.
- **`Arc<Config>`**, and more generally `Arc<Everything-read-only>`. Many services pass an `Arc<Config>` to every component: cloning it per task costs one atomic increment, and nobody has to choose between a lifetime parameter and a deep copy.

The trade is immutability. To change an `Arc<str>` you build a new one. That is usually what you wanted anyway for shared data, and when it is not, the previous lesson's snapshot-and-swap pattern is the next step.

## Moving out of `&mut` instead of cloning

The most common clone that a better idiom removes is the one that copies a field out of `&mut self`. Iterating over a queue while calling a `&mut self` method fails:

```rust fails
pub struct Worker {
    queue: Vec<String>,
    done: Vec<String>,
}

impl Worker {
    fn run(&mut self, job: &str) {
        self.done.push(format!("ran {job}"));
    }

    pub fn run_all(&mut self) {
        for job in &self.queue {
            self.run(job);
        }
        self.queue.clear();
    }
}
```

```text
error[E0502]: cannot borrow `*self` as mutable because it is also borrowed as immutable
  --> examples/drain.rs:13:13
   |
12 |         for job in &self.queue {
   |                    -----------
   |                    |
   |                    immutable borrow occurs here
   |                    immutable borrow later used here
13 |             self.run(job);
   |             ^^^^^^^^^^^^^ mutable borrow occurs here
```

`for job in self.queue.clone()` compiles and copies every job. The queue is about to be cleared anyway, so move it out instead:

```rust
use std::mem;
use std::thread::{self, JoinHandle};

pub struct Worker {
    queue: Vec<String>,
    done: Vec<String>,
    flusher: Option<JoinHandle<usize>>,
}

impl Worker {
    fn run(&mut self, job: &str) {
        self.done.push(format!("ran {job}"));
    }

    pub fn run_all(&mut self) {
        // Move the queue out and leave an empty Vec behind: no copy, and
        // `self` is free to be borrowed mutably inside the loop.
        for job in mem::take(&mut self.queue) {
            self.run(&job);
        }
    }

    /// Hands the finished batch to a background thread, starting a new one.
    pub fn flush(&mut self) {
        let batch = mem::replace(&mut self.done, Vec::with_capacity(16));
        self.flusher = Some(thread::spawn(move || batch.len()));
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // `drop` gets `&mut self`; `Option::take` moves the handle out of it.
        if let Some(handle) = self.flusher.take() {
            println!("flushed {} results", handle.join().unwrap());
        }
    }
}

fn main() {
    let mut w = Worker {
        queue: vec!["resize".to_string(), "thumbnail".to_string()],
        done: Vec::new(),
        flusher: None,
    };
    w.run_all();
    println!("queue {:?}, done {:?}", w.queue, w.done);
    w.flush();
    println!("done after flush: {:?}", w.done);
}
```

```text
queue [], done ["ran resize", "ran thumbnail"]
done after flush: []
flushed 2 results
```

The mechanism is the rule behind E0507 ("cannot move out of … which is behind a mutable reference"): through `&mut T` you may change a value but not leave a hole in it, because the owner will still drop it. These functions move a value out *and* leave a valid one behind in the same step:

| Function | Leaves behind | Use for |
|---|---|---|
| `mem::take(&mut x)` | `T::default()` (an empty `Vec` or `String` does not allocate) | Draining a buffer, handing over accumulated results |
| `mem::replace(&mut x, v)` | `v`, which you choose | Enum state machines (`mem::replace(&mut self.state, State::Idle)`), types without `Default` |
| `mem::swap(&mut a, &mut b)` | Each other's values | Double buffering |
| `Option::take(&mut opt)` | `None` | Optional resources: a join handle, a sender to close, in `Drop` especially |
| `Vec::drain(..)`, `Vec::extract_if(..)` (stable since 1.87) | The elements not drained | Moving out part of a collection |

Clippy steers you to them: `mem_replace_with_default` and `mem_replace_option_with_none` (style) rewrite `mem::replace(&mut x, Default::default())` and `mem::replace(&mut opt, None)` as `take`, and `manual_take` (complexity) spots the hand-written version. The "Fix it" exercise below is a state machine built on `mem::replace`.

## Finding the accidental copies

### The lints, on clippy 0.1.98

Each lint below was checked against the pinned clippy: its group and default level come from `cargo clippy -- -W help`, and each one fired on a small example in this lesson's example files.

| Lint | Group, default | Catches | Caveats |
|---|---|---|---|
| `clone_on_copy` | complexity, on | `.clone()` on a `Copy` type | None worth mentioning |
| `unnecessary_to_owned` | perf, on | `f(&s.to_string())` and similar, where a borrow would do | Its documentation lists a false positive when the owned copy is iterated and the original later mutated |
| `redundant_clone` | nursery, off | A clone of an owned value that is then dropped unused | Moved to nursery in mid-2023 after false positives; its documentation now warns of false *negatives*: in the opening it caught only the `.to_string()`, not `lines.clone()` or the clones inside `format!` |
| `implicit_clone` | pedantic, off | `.to_owned()`, `.to_vec()`, `.to_string()` on a value that is already owned, which are clones under another name | Its suggestion is `.clone()`, which may itself be redundant |
| `needless_pass_by_value` | pedantic, off | Owned parameters the body only reads | Its fix changes the signature (a breaking change for a public function), and its documentation notes a generic `Borrow` bound is sometimes better than `&T` |
| `large_types_passed_by_value` | pedantic, off | `Copy` arguments over 256 bytes (configurable) | Skips exported functions unless `avoid-breaking-exported-api` is turned off |
| `clone_on_ref_ptr` | restriction, off | `x.clone()` on `Rc`, `Arc`, `Weak` | Style, not cost: it makes cheap clones look different from deep ones |

A sensible configuration turns on the two pedantic lints that catch the costly patterns (`needless_pass_by_value`, `implicit_clone`) and `clone_on_ref_ptr`, and leaves `redundant_clone` to occasional runs because of its history. On this platform the exercises add the lints each one names to the defaults, and the judge does not accept `allow` or `expect` attributes in your file, so a lint is satisfied by changing the code.

### Counting allocations

The lints miss the expensive copy in the opening, and a profiler finds it only if the function is hot enough to show. The direct measurement is to count allocations, with a global allocator that wraps the system one:

```rust
/// Counts allocator calls; everything else goes to the system allocator.
struct Counting;
static CALLS: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;
```

Read `CALLS` before and after a call, in a test or a small benchmark binary. That is how the opening's 20,544 against 240 was measured, and a test that asserts an upper bound on the count keeps a hot path from regressing silently. For a full picture (which call sites allocate, how much, how long it lives), the [`dhat`](https://docs.rs/dhat) crate records a heap profile from inside the program; the tooling module's [performance and profiling](/learn/rust/tooling-and-production/performance-and-profiling) lesson uses both.

## A checklist for review

For each `clone`, `to_string`, `to_owned`, `to_vec`, `into` and `collect` in a diff:

1. **Is it a handle?** `Arc`, `Rc`, `Bytes`, a pool, a channel sender: cheap by design. Prefer `Arc::clone(&x)` so it reads as one. Done.
2. **Is it `Copy`?** Remove the `.clone()`.
3. **Does the copy have to outlive the original?** Stored, returned, sent to a task: it is a boundary. Keep it, and make sure it happens once, at the boundary, not in a helper that every path calls.
4. **Is it only there to call something that reads?** Fix the callee's signature.
5. **Is it only there to escape a borrow conflict?** Try, in order: narrowing the borrow, iterating by reference, `mem::take` or `mem::replace`, splitting the struct so the two borrows touch different fields. Keep the clone only if all four make the code worse.
6. **Is it in a loop or on a per-request path?** Then its size matters: price it with the table above or measure it with the counting allocator.
7. **Is a whole structure being cloned to read part of it?** Borrow the part.
8. **Would a cheap-clone type remove the question?** For immutable data with many owners, switch to `Arc<T>`, `Arc<str>` or `Bytes` once instead of reviewing every clone forever.

## What the community settled on, and where it still argues

Settled: `clone` on `Copy` types is noise; `Rc::clone`/`Arc::clone` are not costs to worry about one at a time; signatures borrow what they read and take what they keep (C-CALLER-CONTROL); a clone in a hot loop needs a reason.

The live argument is about everything else, and it has two camps. **"Just clone it"** is the advice most newcomers get, and it has good authority: The Book's "The Trade-Offs of Using `clone`", and the Rust Performance Book's "Heap Allocations" chapter, whose `clone` section says clone is a reasonable thing to use in many circumstances and can make code simpler, and that you should use profiling data to see which clones are hot enough to be worth avoiding. **"Never clone"** is the opposite reflex, usually from engineers who came from C++ or who maintain zero-copy parsers: every clone is a failure to model ownership, so ban them with lints and restructure until they are gone. Its cost is code contorted with lifetime parameters to save a few nanoseconds per call, the trap the structs-that-hold-borrows lesson warns about.

This course's position: **clone is a budget, not a sin and not free.** Spend it deliberately at ownership boundaries and on small data, freely in tests and first drafts. Do not spend it on reading, on escaping borrow conflicts that `mem::take` or a narrower borrow resolves, or per item on a hot path. Make cheap clones look cheap (`Arc::clone`) and expensive ones visible. Enforce the shape with `clone_on_copy`, `unnecessary_to_owned`, `implicit_clone` and `needless_pass_by_value`, and find the cost with measurement, because the lints will not.

## When to break the rule

- **Cloning to keep a lock short.** Copy a small value out of a `MutexGuard` and drop the guard, instead of holding the lock while you use it. The clone is cheaper than the contention.
- **Cloning to avoid a lifetime parameter on a long-lived type.** Owning a copy of a short string beats `Config<'a>` spreading through a service.
- **Cloning to make code obviously correct.** Snapshotting state before an operation that may fail halfway, so that the snapshot can be restored, is a clone that buys an invariant.
- **Public API ergonomics.** A builder that takes `impl Into<String>` will allocate for callers who pass `&str`. That is usually the right trade for configuration-time code.

## How it fails in production

**Symptom: CPU rises and p99 climbs in step with request rate; a profile shows `malloc`, `memcpy` and `<HashMap as Clone>::clone` near the top.** Diagnosis: a large read-only structure (configuration, a routing table, a feature-flag map) cloned per request, often by `#[derive(Clone)]` on application state that holds it by value. At 1,000 entries that is about 16 µs and a thousand allocations per request. Fix: hold it as `Arc<T>`; cloning the state then copies a pointer.

**Symptom: a batch job's time grows with the square of its input; 10,000 records take seconds, 100,000 take minutes.** Diagnosis: a clone of a growing collection inside the loop that grows it (`let snapshot = results.clone();` to check something, or passing `results.clone()` to a validator each iteration). Fix: pass `&results`; if a snapshot is really needed, take it once.

**Symptom: an update "does nothing": a counter stays at zero, a cache never warms, a setting reverts.** Diagnosis: a clone of something that was supposed to be shared. A handler wrote `let mut stats = state.stats.clone(); stats.hits += 1;` and incremented a copy that was dropped at the end of the function. Fix: decide whether the data is owned by one component (pass `&mut`) or shared (an `Arc` around an atomic or a lock), and make the type say so. A `.clone()` on a type that contains mutable state deserves the same question in review as one in a loop.

**Symptom: a minor release of your library breaks downstream builds with E0382.** Diagnosis: a public type lost `Copy` because it gained a non-`Copy` field. Fix: for this release, a major version. For the future, derive `Copy` on public types only when they are values by nature.

## What a reviewer flags

- **`.clone()` on the collection being iterated, or inside a loop on an unchanging value.** Iterate by reference; `mem::take`; hoist.
- **A parameter taken by value and only read, so callers clone to call it.** `&T`, `&str`, `&[T]`.
- **A whole struct cloned to read a field.**
- **`.to_string()`/`.to_owned()`/`.to_vec()` on something already owned.** It is a clone; treat it as one.
- **`x.clone()` on an `Arc` or `Rc`.** `Arc::clone(&x)`, so the cheap ones look cheap.
- **`#[derive(Copy)]` on a public type that models business data.** It may need a `String` next year.
- **A per-request clone of configuration or other read-only shared data.** `Arc<T>`.
- **A clone of a value that contains mutable state, followed by a mutation.** Is that a fork you meant?

## Exercises

```exercise
id: move-out-of-mut
title: "Fix it: move out of `&mut self` without cloning"
prompt: |
  `Uploader` receives one file at a time in chunks. It does not compile: `finish` and
  `take_completed` both try to move a field out of `&mut self` (E0507). The compiler suggests
  `.clone()`, which would copy every chunk of every upload and every recorded name to hand over
  data that is about to be thrown away.

  Make it compile by moving the values out instead, with the standard library's functions for
  moving out of a `&mut` place and leaving a valid value behind. An upload with no data yet must be
  refused with `UploadError::Empty` and stay open, so that more chunks can still arrive.

  Done when the tests pass and clippy is quiet, with no `Clone` derive or impl, no `.clone()`,
  `.to_vec()` or `.to_owned()`, and no `unsafe`.
languages: [rust]
starter:
  rust: |
    #[derive(Debug, PartialEq, Eq)]
    pub enum UploadError {
        NotStarted,
        AlreadyStarted,
        Empty,
    }

    #[derive(Debug)]
    enum State {
        Idle,
        Receiving { name: String, chunks: Vec<Vec<u8>> },
    }

    /// Receives one file at a time, in chunks.
    #[derive(Debug)]
    pub struct Uploader {
        state: State,
        completed: Vec<(String, usize)>,
    }

    impl Default for Uploader {
        fn default() -> Self {
            Uploader {
                state: State::Idle,
                completed: Vec::new(),
            }
        }
    }

    impl Uploader {
        pub fn start(&mut self, name: &str) -> Result<(), UploadError> {
            if let State::Receiving { .. } = self.state {
                return Err(UploadError::AlreadyStarted);
            }
            self.state = State::Receiving {
                name: name.to_string(),
                chunks: Vec::new(),
            };
            Ok(())
        }

        pub fn push(&mut self, chunk: Vec<u8>) -> Result<(), UploadError> {
            match &mut self.state {
                State::Receiving { chunks, .. } => {
                    chunks.push(chunk);
                    Ok(())
                }
                State::Idle => Err(UploadError::NotStarted),
            }
        }

        /// Ends the upload and returns the file's bytes, recording its name and
        /// size. An upload with no data yet is refused and stays open.
        pub fn finish(&mut self) -> Result<Vec<u8>, UploadError> {
            match self.state {
                State::Idle => Err(UploadError::NotStarted),
                State::Receiving { name, chunks } => {
                    if chunks.is_empty() {
                        return Err(UploadError::Empty);
                    }
                    let body = chunks.concat();
                    self.completed.push((name, body.len()));
                    self.state = State::Idle;
                    Ok(body)
                }
            }
        }

        /// Hands over the uploads completed so far and forgets them.
        pub fn take_completed(&mut self) -> Vec<(String, usize)> {
            let done = self.completed;
            self.completed = Vec::new();
            done
        }
    }
test_file:
  rust: |
    use exercise::*;

    #[test]
    fn an_upload_joins_its_chunks() {
        let mut up = Uploader::default();
        up.start("a.txt").unwrap();
        up.push(vec![1, 2]).unwrap();
        up.push(vec![3]).unwrap();
        assert_eq!(up.finish(), Ok(vec![1, 2, 3]));
    }

    #[test]
    fn finishing_records_the_name_and_size() {
        let mut up = Uploader::default();
        up.start("a.txt").unwrap();
        up.push(vec![0; 10]).unwrap();
        up.finish().unwrap();
        assert_eq!(up.take_completed(), [("a.txt".to_string(), 10)]);
    }

    #[test]
    fn take_completed_empties_the_list() {
        let mut up = Uploader::default();
        up.start("a.txt").unwrap();
        up.push(vec![1]).unwrap();
        up.finish().unwrap();
        assert_eq!(up.take_completed().len(), 1);
        assert!(
            up.take_completed().is_empty(),
            "a second call should find nothing new"
        );
    }

    #[test]
    fn an_empty_upload_is_refused_and_stays_open() {
        let mut up = Uploader::default();
        up.start("a.txt").unwrap();
        assert_eq!(up.finish(), Err(UploadError::Empty));
        up.push(vec![9]).unwrap();
        assert_eq!(up.finish(), Ok(vec![9]));
        assert_eq!(up.take_completed(), [("a.txt".to_string(), 1)]);
    }

    #[test]
    fn nothing_works_before_start() {
        let mut up = Uploader::default();
        assert_eq!(up.push(vec![1]), Err(UploadError::NotStarted));
        assert_eq!(up.finish(), Err(UploadError::NotStarted));
    }

    #[test]
    fn one_upload_at_a_time() {
        let mut up = Uploader::default();
        up.start("a.txt").unwrap();
        assert_eq!(up.start("b.txt"), Err(UploadError::AlreadyStarted));
        up.push(vec![1]).unwrap();
        up.finish().unwrap();
        up.start("b.txt").unwrap();
        up.push(vec![2, 2]).unwrap();
        up.finish().unwrap();
        assert_eq!(
            up.take_completed(),
            [("a.txt".to_string(), 1), ("b.txt".to_string(), 2)]
        );
    }
forbid:
  - pattern: '\bClone\b|\.clone\(\)'
    message: "Nothing here needs a copy: move the state out of `self` and leave a valid value behind."
  - pattern: '\.to_vec\(\)|\.to_owned\(\)'
    message: "`to_vec` and `to_owned` are clones under another name."
  - pattern: '\bunsafe\b|ptr::read'
    message: "No unsafe: `std::mem` has a safe function for this."
hints:
  - "`std::mem::take(&mut self.completed)` returns the `Vec` and leaves an empty one in its place."
  - "`State` has no `Default`, so for `finish` use `std::mem::replace(&mut self.state, State::Idle)` and match on the value it returns."
  - "In the empty case you now own `name` and `chunks`: put them back into `self.state` before returning the error."
time_limit_ms: 3000
```

```exercise
id: clone-free-report
title: "Make it idiomatic: a sales report without the clones"
prompt: |
  This report module passes every test, and it copies something at almost every step: whole orders
  to total them, every item to filter them, every customer name to count by it, a vector to sort
  it, and every order twice to split a list.

  The reviewer's rule is the lesson's: borrow what you read, and copy only what has to outlive the
  input. Here that is the customer names in `top_customers`' result and the SKUs in
  `premium_skus`' result, built once at the end; nothing else needs a copy. In `archive`, the
  orders should move out of the list rather than be copied out of it.

  Keep the public functions' signatures and the tests green. Done when clippy is quiet with
  `needless_pass_by_value`, `redundant_clone` and `implicit_clone` added, and no `.clone()`,
  `Clone::clone` or `.cloned()` is left in the file.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;

    #[derive(Debug, Clone, PartialEq)]
    pub struct Item {
        pub sku: String,
        pub cents: u64,
        pub qty: u32,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Order {
        pub id: u64,
        pub customer: String,
        pub items: Vec<Item>,
    }

    /// The order's total in cents.
    fn order_total(order: Order) -> u64 {
        order.items.iter().map(|i| i.cents * u64::from(i.qty)).sum()
    }

    /// The ids of every order, in order.
    pub fn order_ids(orders: &[Order]) -> Vec<u64> {
        orders.iter().map(|o| o.id.clone()).collect()
    }

    /// Each customer's total spend, highest first (ties by name), at most `n` rows.
    pub fn top_customers(orders: &[Order], n: usize) -> Vec<(String, u64)> {
        let mut spend: HashMap<String, u64> = HashMap::new();
        for order in orders {
            let total = order_total(order.clone());
            *spend.entry(order.customer.clone()).or_insert(0) += total;
        }
        let mut ranked: Vec<(String, u64)> = spend.iter().map(|(c, t)| (c.clone(), *t)).collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        ranked.truncate(n);
        ranked
    }

    /// SKUs sold anywhere at a unit price above `cents`, sorted, without repeats.
    pub fn premium_skus(orders: &[Order], cents: u64) -> Vec<String> {
        let all_items: Vec<Item> = orders.iter().flat_map(|o| o.items.to_vec()).collect();
        let skus: Vec<String> = all_items
            .iter()
            .filter(|i| i.cents > cents)
            .map(|i| i.sku.to_owned())
            .collect();
        let mut sorted = skus.clone();
        sorted.sort();
        sorted.dedup();
        sorted
    }

    /// Removes every order of `customer` from `orders` and returns them, oldest
    /// first. The other orders stay, in their original order.
    pub fn archive(orders: &mut Vec<Order>, customer: &str) -> Vec<Order> {
        let archived: Vec<Order> = orders
            .iter()
            .filter(|o| o.customer == customer)
            .cloned()
            .collect();
        let kept: Vec<Order> = orders
            .iter()
            .filter(|o| o.customer != customer)
            .cloned()
            .collect();
        *orders = kept;
        archived
    }
test_file:
  rust: |
    use exercise::*;

    fn item(sku: &str, cents: u64, qty: u32) -> Item {
        Item {
            sku: sku.to_string(),
            cents,
            qty,
        }
    }

    fn order(id: u64, customer: &str, items: Vec<Item>) -> Order {
        Order {
            id,
            customer: customer.to_string(),
            items,
        }
    }

    fn orders() -> Vec<Order> {
        vec![
            order(1, "ana", vec![item("mug", 900, 2), item("lamp", 4500, 1)]),
            order(2, "bo", vec![item("mug", 900, 1)]),
            order(3, "ana", vec![item("rug", 12000, 1)]),
            order(4, "cy", vec![item("lamp", 4500, 2), item("pen", 150, 10)]),
        ]
    }

    #[test]
    fn order_ids_keep_their_order() {
        assert_eq!(order_ids(&orders()), [1, 2, 3, 4]);
    }

    #[test]
    fn top_customers_rank_by_spend() {
        let top = top_customers(&orders(), 2);
        assert_eq!(top.len(), 2);
        assert_eq!((top[0].0.as_str(), top[0].1), ("ana", 18300));
        assert_eq!((top[1].0.as_str(), top[1].1), ("cy", 10500));
    }

    #[test]
    fn top_customers_break_ties_by_name() {
        let tied = vec![
            order(1, "zoe", vec![item("mug", 900, 1)]),
            order(2, "amy", vec![item("mug", 900, 1)]),
        ];
        let top = top_customers(&tied, 5);
        let names: Vec<&str> = top.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(names, ["amy", "zoe"]);
    }

    #[test]
    fn premium_skus_are_sorted_and_unique() {
        assert_eq!(premium_skus(&orders(), 1000), ["lamp", "rug"]);
        assert!(premium_skus(&orders(), 20000).is_empty());
    }

    #[test]
    fn archive_moves_one_customers_orders_out() {
        let mut all = orders();
        let archived = archive(&mut all, "ana");
        let archived_ids: Vec<u64> = archived.iter().map(|o| o.id).collect();
        let kept_ids: Vec<u64> = all.iter().map(|o| o.id).collect();
        assert_eq!(archived_ids, [1, 3]);
        assert_eq!(kept_ids, [2, 4]);
    }
lints: [clippy::needless_pass_by_value, clippy::redundant_clone, clippy::implicit_clone]
forbid:
  - pattern: '\.clone\(\)|\bClone::clone\b'
    message: "Each remaining copy should be a decision: borrow what you read, and build owned values only for the result."
  - pattern: '\.cloned\(\)'
    message: "`cloned()` copies every element; move them, or borrow them."
hints:
  - "`order_total` only reads its order: take `&Order`. A `HashMap<&str, u64>` keyed by `&order.customer` counts without copying a name."
  - "Sort and truncate the borrowed `(&str, u64)` pairs, then turn only the survivors into `String`s."
  - "For `archive`, `std::mem::take(orders)` gives you the `Vec` by value; `into_iter().partition(…)` splits it without copying an order."
time_limit_ms: 3000
```

## Senior signals

- You treat every `clone` as a cost you decided to pay, and can say for each one in a diff whether it is a boundary, a handle, or a symptom.
- You know the orders of magnitude: a `Copy` under a nanosecond, an `Rc` bump about half a nanosecond, an `Arc` bump about 7 ns, a small deep copy 10 to 20 ns, a 64 KiB copy half a microsecond, a 1,000-entry map 16 µs.
- You derive `Copy` on values by nature and leave it off public types that may grow, knowing that removing it is a breaking change.
- You move out of `&mut` with `mem::take`, `mem::replace` and `Option::take` instead of cloning, and know why E0507 exists.
- You make shared immutable data cheap to clone by type (`Arc<T>`, `Arc<str>`, `Bytes`) rather than policing clones one by one.
- You know which clippy lints find which clones, which are off by default, and that none of them finds the expensive one in a loop; you measure with a counting allocator when cost matters.
- You can hold the middle position between "just clone it" and "never clone", and defend it with numbers.

## Check yourself

```quiz
- q: |-
    What does this program print?

    ```rust
    #[derive(Debug, Clone, Copy)]
    struct Counter {
        n: u32,
    }

    fn main() {
        let a = Counter { n: 0 };
        let mut b = a;
        b.n += 1;
        println!("{} {}", a.n, b.n);
    }
    ```
  options: ["`1 1`, because `a` and `b` name the same counter", "`0 1`, because the assignment copied the counter's bits", "Nothing: `a` was moved into `b`, so E0382 at `a.n`", "Nothing: `b.n += 1` needs `a` to be declared `mut`"]
  answer: 1
  explanation: >-
    Counter is Copy, so `let mut b = a` copies it bit for bit and the two values are independent: a.n stays 0. Python's intuition (two names for one object) gives 1 1. Without the Copy derive the assignment would be a move and a.n would be E0382; mutating b needs only b to be mut.
- q: |-
    Which change does a reviewer ask for in this function?

    ```rust
    pub struct Order {
        pub id: u64,
        pub notes: Vec<String>,
        pub cents: Vec<u64>,
    }

    pub fn total(order: &Order) -> u64 {
        let o = order.clone();
        o.cents.iter().sum()
    }

    impl Clone for Order {
        fn clone(&self) -> Self {
            Order { id: self.id, notes: self.notes.clone(), cents: self.cents.clone() }
        }
    }
    ```
  options: ["Sum `order.cents` directly; the clone copies the whole order to read one field", "Wrap `notes` in an `Arc` so the clone of the order becomes cheap", "Take `order: Order` by value so the clone happens at the call site", "Derive `Clone` instead of implementing it by hand"]
  answer: 0
  explanation: >-
    The clone copies both vectors, every note string included, to read one field that a reference already gives: order.cents.iter().sum(). Deriving Clone tidies the impl but keeps the copy; taking the order by value moves the copy to every caller; an Arc makes one field cheaper to copy when nothing needed copying.
- q: >-
    A handler receives State(state) on every request, where AppState derives Clone and holds `curriculum: Arc<Curriculum>` and a 1,000-entry `HashMap<String, u64>` of feature flags by value. Roughly what does axum's per-request clone of the state cost on this machine?
  options: ["About 7 µs, because the curriculum is shared by an atomic count", "Nothing, because axum passes the state by reference to handlers", "About 16 µs, almost all of it the deep copy of the flag map", "About 7 ns, since every field of the state is reference-counted"]
  answer: 2
  explanation: >-
    Cloning the Arc<Curriculum> is one atomic increment, about 7 ns, but the map is held by value, so every clone of the state copies a table, 1,000 keys and 1,000 strings: about 16 µs and a thousand allocations measured here. Axum's State extractor clones the state for each request. Holding the flags as Arc<HashMap<…>> brings the whole clone back to nanoseconds.
- q: >-
    `let done = self.completed;` inside a `&mut self` method fails with E0507, and rustc suggests `self.completed.clone()`. What is the idiomatic fix when the method should hand over the list and leave it empty?
  options: ["`let done = self.completed.drain(..).collect::<Vec<_>>();` in a loop", "`let done = self.completed.clone(); self.completed.clear();`", "`let done = &self.completed;` and return the reference instead", "`let done = std::mem::take(&mut self.completed);`"]
  answer: 3
  explanation: >-
    mem::take moves the Vec out and leaves Vec::default() behind, which does not allocate, so nothing is copied. Clone-then-clear copies every element only to drop the originals; drain-and-collect moves the elements but allocates a new Vec; returning a reference does not hand anything over and keeps self borrowed.
- q: >-
    Which statement about the clone-related lints in clippy 0.1.98 is accurate?
  options: ["`implicit_clone` is on by default and removes `.to_string()` calls on `&str`", "`clone_on_copy` is on by default; `implicit_clone` and `needless_pass_by_value` are pedantic", "`redundant_clone` is on by default and finds every clone whose result is unused", "`clone_on_ref_ptr` is a performance lint that makes `Arc` clones cheaper"]
  answer: 1
  explanation: >-
    clone_on_copy is in the complexity group and warns by default; implicit_clone and needless_pass_by_value are pedantic and must be enabled. redundant_clone moved to nursery in 2023 after false positives and is allow-by-default, and its documentation warns that it misses cases. implicit_clone targets to_owned/to_vec/to_string on values that are already owned, not on &str. clone_on_ref_ptr is a restriction lint about readability: it changes how the clone is written, not what it costs.
```
