---
slug: from-python-to-ownership
title: "From Python to ownership: who owns, who borrows, who may mutate"
description: Take a faithful first-month Rust port of a Python program (clones, index loops, Rc<RefCell<_>> everywhere), rewrite it one ownership decision at a time, read each compiler error as one of three questions about a value, and measure what the port really costs.
minutes: 45
difficulty: medium
tags: [rust, ownership, borrowing, clone, refcell, api-design, languages]
---
Here is a small Python task tracker of the kind every team has somewhere. It has a data model, a collection, an index for lookups, and an update:

```python
from dataclasses import dataclass, field


@dataclass
class Task:
    id: int
    title: str
    assignee: str | None
    tags: list[str] = field(default_factory=list)
    done: bool = False


class Tracker:
    def __init__(self):
        self.tasks: list[Task] = []
        self.by_assignee: dict[str, list[Task]] = {}
        self.next_id = 1

    def add(self, title, assignee=None, tags=()):
        task = Task(self.next_id, title, assignee, list(tags))
        self.next_id += 1
        self.tasks.append(task)
        if assignee is not None:
            self.by_assignee.setdefault(assignee, []).append(task)
        return task

    def find(self, task_id):
        for task in self.tasks:
            if task.id == task_id:
                return task
        return None

    def complete(self, task_id):
        task = self.find(task_id)
        if task is None:
            raise KeyError(task_id)
        task.done = True

    def open_for(self, assignee):
        return [t for t in self.by_assignee.get(assignee, []) if not t.done]

    def titles_tagged(self, tag):
        titles = []
        for i in range(len(self.tasks)):
            if tag in self.tasks[i].tags:
                titles.append(self.tasks[i].title)
        return titles
```

Read it once more and notice what it never says. `tasks` and `by_assignee` hold the *same* `Task` objects, and the design depends on it: `complete` sets `done` on one object and the per-assignee view sees the change. `find` and `open_for` return the tracker's own objects, so a caller who writes `task.assignee = "bo"` has quietly made the index wrong. None of this is visible in a signature. You learn it by reading bodies.

Here is the same program after a month of Rust. It compiles, prints the same two lines as the Python for the same calls, and follows the Python line by line:

```rust
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub struct Task {
    pub id: u64,
    pub title: String,
    pub assignee: Option<String>,
    pub tags: Vec<String>,
    pub done: bool,
}

#[derive(Default)]
pub struct Tracker {
    tasks: Vec<Rc<RefCell<Task>>>,
    by_assignee: HashMap<String, Vec<Rc<RefCell<Task>>>>,
    next_id: u64,
}

impl Tracker {
    pub fn add(
        &mut self,
        title: &String,
        assignee: Option<String>,
        tags: &Vec<String>,
    ) -> Rc<RefCell<Task>> {
        self.next_id += 1;
        let task = Rc::new(RefCell::new(Task {
            id: self.next_id,
            title: title.clone(),
            assignee: assignee.clone(),
            tags: tags.clone(),
            done: false,
        }));
        self.tasks.push(task.clone());
        if let Some(name) = assignee {
            self.by_assignee
                .entry(name)
                .or_insert(Vec::new())
                .push(task.clone());
        }
        task
    }

    pub fn find(&self, id: u64) -> Option<Rc<RefCell<Task>>> {
        for task in self.tasks.iter() {
            if task.borrow().id == id {
                return Some(task.clone());
            }
        }
        None
    }

    pub fn complete(&self, id: u64) -> bool {
        match self.find(id) {
            Some(task) => {
                task.borrow_mut().done = true;
                true
            }
            None => false,
        }
    }

    pub fn open_for(&self, assignee: String) -> Vec<Task> {
        let mut result = Vec::new();
        if let Some(tasks) = self.by_assignee.get(&assignee) {
            for task in tasks {
                if !task.borrow().done {
                    result.push(task.borrow().clone());
                }
            }
        }
        result
    }

    pub fn titles_tagged(&self, tag: &String) -> Vec<String> {
        let mut titles = Vec::new();
        for i in 0..self.tasks.len() {
            let task = self.tasks[i].borrow();
            if task.tags.contains(tag) {
                titles.push(task.title.clone());
            }
        }
        titles
    }
}
```

A reviewer sends it back with five comments.

1. **Who owns a task?** Every task has three owners: `tasks`, the assignee's list in `by_assignee`, and whoever kept the handle `add` returned. `Rc<RefCell<_>>` is how you write "the runtime will sort it out" in Rust, which is exactly the decision Rust wants you to make yourself.
2. **`complete(&self)` mutates.** The signature promises the tracker is only read; `borrow_mut()` changes it anyway. The borrow rules are still enforced, but at run time, by a counter inside each `RefCell`, and a violation is a panic.
3. **`find` hands out the tracker's insides.** A caller can `borrow_mut()` the task and change `assignee` without touching `by_assignee`. The Python bug survived the port intact.
4. **The parameters are backwards.** `add` borrows the title and tags it is going to keep, then clones them, so every task's strings are allocated twice. `open_for` takes ownership of a name it only reads, so every caller allocates a `String` to ask a question.
5. **Copies to let someone look.** `open_for` returns `Vec<Task>`: a deep copy of every open task (title, assignee, each tag) so the caller can read it. `titles_tagged` counts indices and clones every title it finds.

Clippy, with its default lints, flags three lines: the `&String` and the `&Vec<String>` (`ptr_arg`) and `or_insert(Vec::new())`. Its pedantic group adds `needless_pass_by_value` on `open_for`. Nothing flags the `Rc<RefCell<_>>`, the `&self` that mutates, the handle `find` leaks or the copies in `open_for`. Lints see shapes. The review is about responsibility, and that is what this module teaches.

## The shift: a signature says who is responsible

In Python every name is a reference. Assigning, passing, returning and appending to a list all copy a pointer and bump the object's reference count, and the object lives while anything points at it ([values, references and mutation](/learn/foundations/how-code-runs/values-references-and-mutation) and [memory management](/learn/foundations/how-code-runs/memory-management) trace both). That is why the tracker never had to decide who owns a `Task`: everybody does, and the runtime frees it when the last reference goes. The price is that `def open_for(self, assignee)` tells you nothing. Is the list it returns a copy, or the tracker's own tasks? May you change them? Will changing one corrupt the index? You find out by reading the body, or in production.

Rust has no runtime to sort out lifetimes, so the signature has to. Every value in a design gets three questions, and every parameter and return type is an answer:

| Question | What answers it in a signature | The error when the code disagrees |
|---|---|---|
| **Who owns it?** Exactly one owner frees it. | `T` by value: the callee or the struct now owns it | E0382, use of a moved value |
| **Who needs to read it, and for how long?** | `&T`: a shared borrow that must end before the owner changes or drops the value | E0502 or E0505: a borrow still in use when the owner wants it back |
| **Who needs to change it?** | `&mut T`, exclusive while it lasts; or the owner itself | E0594 or E0596: a write through a shared reference; E0499: two exclusive borrows at once |

[Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) traced how the borrow checker arrives at E0502, line by line. This lesson reads the errors the other way round. Each one is one of the three questions, asked about a specific value at a specific line, and the fix is to answer the question, not to make the error go away. `.clone()` makes almost every one of them go away, which is why the port is full of it.

## The rewrite, one decision at a time

### Who owns a task: the tracker, once

This is the first thing anyone porting the tracker writes, and the first error they meet:

```rust fails
use std::collections::HashMap;

pub struct Task {
    pub id: u64,
    pub title: String,
    pub done: bool,
}

pub struct Tracker {
    tasks: Vec<Task>,
    by_assignee: HashMap<String, Vec<Task>>,
}

impl Tracker {
    pub fn add(&mut self, id: u64, title: String, assignee: String) {
        let task = Task {
            id,
            title,
            done: false,
        };
        self.tasks.push(task);
        self.by_assignee.entry(assignee).or_default().push(task);
    }
}
```

```text
error[E0382]: use of moved value: `task`
  --> examples/e0382.rs:22:60
   |
16 |         let task = Task {
   |             ---- move occurs because `task` has type `Task`, which does not implement the `Copy` trait
...
21 |         self.tasks.push(task);
   |                         ---- value moved here
22 |         self.by_assignee.entry(assignee).or_default().push(task);
   |                                                            ^^^^ value used here after move
   |
note: if `Task` implemented `Clone`, you could clone the value
  --> examples/e0382.rs:3:1
   |
 3 | pub struct Task {
   | ^^^^^^^^^^^^^^^ consider implementing `Clone` for this type
...
21 |         self.tasks.push(task);
   |                         ---- you could clone this value
```

The compiler is asking "who owns this task, `tasks` or `by_assignee`?", and its note offers the answer "both, as copies". Take the suggestion (`#[derive(Clone)]`, `push(task.clone())`) and the program compiles and is wrong. With `complete` written to update `tasks`, the assignee's view never hears about it. Completing task 1 and then asking for ana's open tasks printed:

```text
["Rotate the TLS certificate", "Write the incident review"]
```

Two owners of one fact diverge the moment one of them changes. `Rc<RefCell<Task>>` fixes that by making both collections point at one task again, which is Python's semantics with a run-time borrow counter attached. That is how the reflex forms: clone, find the stale copy, reach for `Rc<RefCell<_>>`.

The real answer is that the index never needed to own anything. It needs to *find* tasks. So the tracker owns every task, once, and the index stores where they are:

```rust
#[derive(Default)]
pub struct Tracker {
    tasks: Vec<Task>,
    // Positions in `tasks`, which only grows, so a position never goes stale.
    by_assignee: HashMap<String, Vec<usize>>,
    next_id: u64,
}
```

A position is a borrow the compiler does not track, so its validity is now your invariant: here, nothing is ever removed from `tasks`. Once tasks can be deleted, positions go stale and you want stable ids or a generational index. [Structs that hold borrows](/learn/rust/ownership-in-practice/structs-that-hold-borrows) covers indices and arenas properly, and [shared ownership and interior mutability](/learn/rust/ownership-in-practice/shared-ownership-and-interior-mutability) covers the data that really does have several owners.

### Who reads, and for how long: the result borrows from the tracker

`find` and `open_for` only read, so they borrow, and so do their results:

```rust
pub fn find(&self, id: u64) -> Option<&Task> {
    self.tasks.iter().find(|t| t.id == id)
}
```

```rust
pub fn open_for(&self, assignee: &str) -> Vec<&Task> {
    let Some(positions) = self.by_assignee.get(assignee) else {
        return Vec::new();
    };
    positions
        .iter()
        .map(|&p| &self.tasks[p])
        .filter(|t| !t.done)
        .collect()
}
```

`Option<&Task>` lets a caller read a task and nothing else: no `borrow_mut()`, no reassigning behind the index's back, and no allocation. `assignee: &str` accepts a literal, a `String` or a slice of a request path without anyone allocating. And the `&` in `Vec<&Task>` is a promise with a duration. By lifetime elision the references borrow from `self`, so they are valid while the tracker is not being changed, and the compiler holds the caller to it:

```rust fails
fn main() {
    let mut tracker = Tracker::default();
    tracker.add(
        "Rotate the TLS certificate".to_string(),
        Some("ana".to_string()),
        vec![],
    );
    let open = tracker.open_for("ana");
    for task in &open {
        tracker.complete(task.id);
    }
    println!("closed {} tasks", open.len());
}
```

```text
error[E0502]: cannot borrow `tracker` as mutable because it is also borrowed as immutable
  --> examples/e0502.rs:84:9
   |
82 |     let open = tracker.open_for("ana");
   |                ------- immutable borrow occurs here
83 |     for task in &open {
84 |         tracker.complete(task.id);
   |         ^^^^^^^^^^^^^^^^^^^^^^^^^ mutable borrow occurs here
85 |     }
86 |     println!("closed {} tasks", open.len());
   |                                 ---- immutable borrow later used here
```

The question being asked: you are reading these tasks until the `println!`, and you want to change the tracker before then; which is it? Python would run this loop happily, because `open_for` built a new list. Here, "reading for that long" is the claim to revisit. Copy out what you need (`let ids: Vec<u64> = … .map(|t| t.id).collect()`), take the count before the loop, or give the tracker a `complete_all_for(&mut self, assignee: &str)` method, which owns both the reading and the writing. Each is a decision about how long the reading lasts. [Borrowing in signatures](/learn/rust/ownership-in-practice/borrowing-in-signatures) works through parameter and return types in full, including when the lifetime must be written out.

### What the tracker keeps, it takes

```rust
pub fn add(&mut self, title: String, assignee: Option<String>, tags: Vec<String>) -> u64 {
    self.next_id += 1;
    let id = self.next_id;
    if let Some(name) = &assignee {
        let position = self.tasks.len();
        self.by_assignee
            .entry(name.clone())
            .or_default()
            .push(position);
    }
    self.tasks.push(Task {
        id,
        title,
        assignee,
        tags,
        done: false,
    });
    id
}
```

`add` stores the title and tags, so it takes them by value. A caller holding a `String` it no longer needs (a deserialised request body, say) moves it in, and nothing is copied. A caller that wants to keep its copy writes `.clone()` at the call site, where the cost is visible to whoever reads that code. The port's `&String` plus `clone()` made that choice for every caller, and always chose to copy. `add` also returns an id rather than a handle, so the only way to change a task is through the tracker.

One clone is left, and it is a decision rather than a reflex. The index key and the task's `assignee` are two owners of the same name, because both need it: the key to be looked up, the task to be read. `entry` requires an owned key even when the key is already present, so this costs one small allocation per `add`. Looking the name up with `get_mut` first would make it one per assignee. [The clone budget](/learn/rust/ownership-in-practice/the-clone-budget) is about telling these deliberate clones from the reflexive ones.

### The loop wants an iterator

```rust
pub fn titles_tagged(&self, tag: &str) -> Vec<&str> {
    self.tasks
        .iter()
        .filter(|t| t.tags.iter().any(|x| x == tag))
        .map(|t| t.title.as_str())
        .collect()
}
```

The chain says what the index loop made you reconstruct: walk the tasks, keep those with the tag, take their titles. There are no indices to get wrong and no clones, because the titles are borrowed from the tracker. One small trap: `t.tags.contains(tag)` no longer compiles, because `Vec<String>::contains` wants a `&String` and `tag` is a `&str` (E0308, "expected `&String`, found `&str`"); `iter().any(|x| x == tag)` compares a `String` with a `str` directly. [Iterators over indices](/learn/rust/ownership-in-practice/iterators-over-indices) covers the vocabulary and measures what index loops cost.

### Who may change a task: whoever holds `&mut Tracker`

```rust
pub fn complete(&mut self, id: u64) -> bool {
    match self.tasks.iter_mut().find(|t| t.id == id) {
        Some(task) => {
            task.done = true;
            true
        }
        None => false,
    }
}
```

`&mut self` is now the tracker's statement that `complete` changes it, and it is the only way in. Without the `RefCell`, the port's `&self` signature stops compiling the moment you try to change a task through it:

```rust fails
pub struct Task {
    pub id: u64,
    pub done: bool,
}

pub struct Tracker {
    tasks: Vec<Task>,
}

impl Tracker {
    pub fn complete(&self, id: u64) -> bool {
        match self.tasks.iter().find(|t| t.id == id) {
            Some(task) => {
                task.done = true;
                true
            }
            None => false,
        }
    }
}
```

```text
error[E0594]: cannot assign to `task.done`, which is behind a `&` reference
  --> examples/e0594.rs:14:17
   |
13 |             Some(task) => {
   |                  ---- consider changing this binding's type to be: `&mut Task`
14 |                 task.done = true;
   |                 ^^^^^^^^^^^^^^^^ `task` is a `&` reference, so it cannot be written to
```

The third question: who needs to change this task? `complete` does, so it must say so, and every caller of `complete` must hold the tracker exclusively while it runs. That is the rule that made the E0502 above possible to report at all.

The rewrite is shorter than the port, has one clone where the port had eight, and its signatures answer the review: one owner, borrowed views, ownership taken where it is kept, mutation in plain sight. The shelf exercise below asks you to make the same moves on a smaller port.

## What the port costs, measured

Both versions were loaded with 10,000 tasks spread over 100 assignees, each with two of 20 tags; then every third task was completed, every assignee's open list fetched and every tag queried. A counting global allocator recorded allocations. Measured with `rustc 1.98.1` in release mode on a 32-thread Ryzen 9 9950X3D under WSL2, best of seven rounds per run. The machine is shared: the ranges are the spread over four runs at moderate load, and two runs on a busy machine were up to twice as slow with the same ratios. Python is 3.14 on the same machine, best of seven.

| Operation, per call | Port | Rewrite | Python 3.14 |
|---|---|---|---|
| `add` | 119–121 ns, 6 allocations | 39–40 ns, 1 allocation | |
| `complete` (a linear scan of 10,000 tasks) | 3.4–3.9 µs | 1.5–1.6 µs | 37 µs |
| `open_for` (67 open tasks returned) | 9.0–12.4 µs, 340 allocations | 0.21–0.27 µs, 6 allocations | 1.0 µs |
| `titles_tagged` (1,000 titles returned) | 60–76 µs, 1,009 allocations | 34–39 µs, 9 allocations | 245 µs |

Read the table honestly. `add` is three times faster without the copies, but at 120 ns nobody will notice. `complete` is more than twice as fast because 10,000 tasks stored inline in one `Vec` are scanned in order through memory, while the port follows a pointer to a separate allocation per task and checks a `RefCell` flag on each (a `Task` measured 88 bytes inline; a `RefCell<Task>` is 96, and its `Rc` allocation adds two 8-byte counts). The one dramatic row is `open_for`: the port is 40 times slower than the rewrite and nine times slower than the Python it was ported from, because Python returns references to its objects and the port deep-copies five heap values per open task to avoid doing the same. The rewrite's six allocations are the result `Vec` growing, because `collect` cannot know how many tasks survive the filter.

So: in a service that calls `open_for` once per request, the port's 9 µs disappears next to one database round trip, and its allocations are what you would notice first, as allocator time in a profile under load. That is not the reason to rewrite. The reason is that the port's signatures are false (`complete(&self)` mutates, `find` leaks a mutable handle) and the rewrite's are true, which is what lets the compiler check the design for you.

## What the community settled on, and where it still argues

The written-down consensus is consistent.

- **The Rust Programming Language**, chapter 4 ("Understanding Ownership"), states the rules this lesson assumes, and chapter 15's "`RefCell<T>` and the Interior Mutability Pattern" is frank about its cost: borrow violations become a panic at run time, which means finding mistakes "possibly not until your code was deployed to production", plus a small run-time penalty for tracking borrows.
- **The Rust API Guidelines**, C-CALLER-CONTROL ("Caller decides where to copy and place data"): a function that needs ownership of an argument should take ownership rather than borrow and clone it, and a function that does not need ownership should borrow rather than take ownership and drop it. The port breaks both halves, in `add` and in `open_for`.
- **Clippy** encodes the local shapes: `ptr_arg` (style, warns by default) for `&String`, `&Vec<T>` and `&PathBuf` parameters; `needless_pass_by_value` (pedantic, off by default) for owned parameters a function never consumes; `redundant_clone` (nursery, off by default) for clones of values that are dropped unused straight afterwards.

The argument is about when to care. The same book, in chapter 12's "The Trade-Offs of Using `clone`", tells learners it is fine to clone a few strings to make progress: a working program that is a bit inefficient beats an over-optimised first pass, and the efficient version gets easier with experience. The case for that advice is real: a beginner fighting lifetimes on day three learns less than one who ships something. On the other side sit codebases where a `.clone()` or an `Rc` in review needs a reason, because the reflexive version of each spreads: a clone in one signature forces clones in its callers.

This course's position: clone freely in a prototype, and in review require every `.clone()`, `Rc` and `RefCell` to answer one of the three questions in a sentence. "The index and the task both need the name" is an answer. "The borrow checker complained" is not. Default to one owner with borrowed views, and reach for shared ownership only when the data really has several owners whose lifetimes you cannot order.

## When to break the rule

- **A prototype or a spike.** Clone, `Rc`, whatever compiles; the point is to learn whether the program is worth writing. Run `cargo clippy -- -W clippy::redundant_clone -W clippy::needless_pass_by_value` when it becomes a product.
- **Graph-shaped or genuinely shared data.** Observers, a GUI widget tree with parent links, a cache several components hold: here several owners is the truth, and `Rc`/`Arc` with `RefCell`/`Mutex` (or indices into an arena) is the honest model. The lesson on shared ownership draws the line.
- **Values that must outlive the borrow.** A spawned thread or Tokio task may outlive its caller, so it requires `'static` data: it takes ownership, a clone, or an `Arc`. That is ownership answering "for how long", not a reflex.
- **Small values at the edges.** Cloning a ten-byte name once at start-up, or a `Copy` id anywhere, costs nothing worth a design change.
- **A public signature you cannot change.** If `open_for(String)` is published API, fixing it is a breaking change; add the borrowed version beside it and deprecate the old one.

## How it fails in production

**Symptom: completed tasks keep appearing in one view but not another.** A dashboard of "open tasks by person" shows work the main list says is done, and only for tasks completed after start-up. Diagnosis: two owners of one fact. Somewhere a struct was cloned into a second collection to satisfy E0382, and updates reach only one copy; search for `.clone()` on domain types going into a map or a `Vec` other than their home. Fix: one owner, and an index that stores keys or positions.

**Symptom: a panic with `RefCell already borrowed`, on a path no test exercised.** The program below compiles and fails at run time, which is what moving the borrow check into a `RefCell` means:

```rust
use std::cell::RefCell;
use std::rc::Rc;

struct Task {
    done: bool,
}

fn complete(task: &Rc<RefCell<Task>>) {
    task.borrow_mut().done = true;
}

fn main() {
    let task = Rc::new(RefCell::new(Task { done: false }));
    let view = task.borrow(); // a caller is still reading the task
    complete(&task); // compiles, and panics here
    println!("done: {}", view.done);
}
```

```text
thread 'main' (986718) panicked at examples/refcell_panic.rs:9:10:
RefCell already borrowed
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

In real code the reader is three calls up the stack (an event handler iterating a list of `Rc<RefCell<_>>` while a callback it invokes mutates one), and the panic happens only when that path runs. Diagnosis: `RUST_BACKTRACE=1` shows the `borrow_mut` site; the live `borrow` is whatever guard is in scope further up. Fix: end the outer borrow before calling out, and where you can, remove the `RefCell` so that the compiler reports the conflict as E0502 instead.

**Symptom: CPU profiles dominated by `malloc`, `free` and `<Task as Clone>::clone`, and latency that grows with the size of the lists returned.** Diagnosis: read-only APIs that return owned copies, like the port's `open_for` (340 allocations to answer one query). A counting allocator in a benchmark, or a heap profiler such as `heaptrack` or `dhat`, attributes the allocations to their call sites. Fix: return borrowed views (`Vec<&Task>`, or an iterator), and let the few callers that need to keep the data clone it themselves.

## What a reviewer flags

- **`Rc<RefCell<T>>` for data with one natural owner.** Ask who owns it; make the others hold keys, positions or borrows.
- **A `&self` method that mutates through `RefCell`.** The signature hides the change. Take `&mut self` unless shared mutation is the point of the type.
- **Methods that hand out `Rc<RefCell<_>>` or `&mut` to internals.** Callers can break the type's invariants (the index here). Return `&T`, and change state through methods.
- **`&String`, `&Vec<T>` parameters followed by `.clone()`.** The function keeps the value, so take it by value (C-CALLER-CONTROL).
- **Owned parameters the function only reads.** Borrow them: `&str`, `&[T]`.
- **Returning clones so the caller can look.** Return borrows.
- **`#[derive(Clone)]` added to make an E0382 go away.** Ask which of the two copies is the real one.
- **`for i in 0..v.len()` with `v[i]`.** Iterate.

## Exercises

```exercise
id: transfer-without-two-borrows
title: "Fix it: a transfer that needs two accounts at once"
prompt: |
  `Ledger::transfer` does not compile: it holds a mutable borrow of the source account while it asks
  the same map for the target account (E0499). Make it compile without copying an account or the
  map, so that no `.clone()` or `.cloned()` is left in the file.

  The tests also pin down what a transfer must not do: a transfer that fails (unknown account, not
  enough money, the same account on both sides) changes nothing, and the same account on both sides
  is `TransferError::SameAccount`, not a panic.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;

    #[derive(Debug, PartialEq, Eq)]
    pub enum TransferError {
        UnknownAccount(String),
        Insufficient { available: u64, requested: u64 },
        SameAccount,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Entry {
        pub counterparty: String,
        pub amount: i64,
    }

    #[derive(Debug, Default)]
    pub struct Account {
        pub balance: u64,
        pub entries: Vec<Entry>,
    }

    #[derive(Default)]
    pub struct Ledger {
        accounts: HashMap<String, Account>,
    }

    impl Ledger {
        pub fn open(&mut self, name: String, balance: u64) {
            self.accounts.insert(
                name,
                Account {
                    balance,
                    entries: Vec::new(),
                },
            );
        }

        pub fn account(&self, name: &str) -> Option<&Account> {
            self.accounts.get(name)
        }

        /// Moves `amount` from `from` to `to` and records an entry on both sides.
        /// A transfer that fails changes nothing.
        pub fn transfer(&mut self, from: &str, to: &str, amount: u64) -> Result<(), TransferError> {
            let source = self
                .accounts
                .get_mut(from)
                .ok_or_else(|| TransferError::UnknownAccount(from.to_string()))?;
            let target = self
                .accounts
                .get_mut(to)
                .ok_or_else(|| TransferError::UnknownAccount(to.to_string()))?;
            if source.balance < amount {
                return Err(TransferError::Insufficient {
                    available: source.balance,
                    requested: amount,
                });
            }
            source.balance -= amount;
            source.entries.push(Entry {
                counterparty: to.to_string(),
                amount: -(amount as i64),
            });
            target.balance += amount;
            target.entries.push(Entry {
                counterparty: from.to_string(),
                amount: amount as i64,
            });
            Ok(())
        }
    }
test_file:
  rust: |
    use exercise::*;

    fn ledger() -> Ledger {
        let mut ledger = Ledger::default();
        ledger.open("ana".to_string(), 100);
        ledger.open("bo".to_string(), 20);
        ledger
    }

    fn balance(ledger: &Ledger, name: &str) -> u64 {
        ledger.account(name).map_or(0, |a| a.balance)
    }

    #[test]
    fn moves_money_between_accounts() {
        let mut ledger = ledger();
        assert_eq!(ledger.transfer("ana", "bo", 30), Ok(()));
        assert_eq!(balance(&ledger, "ana"), 70, "ana should have 100 - 30");
        assert_eq!(balance(&ledger, "bo"), 50, "bo should have 20 + 30");
    }

    #[test]
    fn records_an_entry_on_both_sides() {
        let mut ledger = ledger();
        assert_eq!(ledger.transfer("ana", "bo", 30), Ok(()));
        let ana = ledger.account("ana").map(|a| &a.entries[..]);
        let bo = ledger.account("bo").map(|a| &a.entries[..]);
        assert_eq!(
            ana,
            Some(
                &[Entry {
                    counterparty: "bo".to_string(),
                    amount: -30
                }][..]
            )
        );
        assert_eq!(
            bo,
            Some(
                &[Entry {
                    counterparty: "ana".to_string(),
                    amount: 30
                }][..]
            )
        );
    }

    #[test]
    fn an_unknown_source_is_an_error() {
        let mut ledger = ledger();
        assert_eq!(
            ledger.transfer("cy", "bo", 1),
            Err(TransferError::UnknownAccount("cy".to_string()))
        );
    }

    #[test]
    fn an_unknown_target_leaves_the_source_untouched() {
        let mut ledger = ledger();
        assert_eq!(
            ledger.transfer("ana", "cy", 30),
            Err(TransferError::UnknownAccount("cy".to_string()))
        );
        assert_eq!(
            balance(&ledger, "ana"),
            100,
            "the failed transfer must not debit ana"
        );
        assert_eq!(
            ledger.account("ana").map(|a| a.entries.len()),
            Some(0),
            "the failed transfer must not record an entry for ana"
        );
    }

    #[test]
    fn insufficient_funds_change_nothing() {
        let mut ledger = ledger();
        assert_eq!(
            ledger.transfer("bo", "ana", 21),
            Err(TransferError::Insufficient {
                available: 20,
                requested: 21
            })
        );
        assert_eq!(balance(&ledger, "bo"), 20);
        assert_eq!(balance(&ledger, "ana"), 100);
    }

    #[test]
    fn a_transfer_to_the_same_account_is_rejected() {
        let mut ledger = ledger();
        assert_eq!(
            ledger.transfer("ana", "ana", 10),
            Err(TransferError::SameAccount)
        );
        assert_eq!(balance(&ledger, "ana"), 100);
    }
forbid:
  - pattern: '\.clone(d)?\(\)'
    message: "Restructure the borrows instead of copying an account or the map: no `.clone()` or `.cloned()`."
hints:
  - "Ask the third question: does `transfer` need both accounts mutably at the same moment? Checking can happen through shared borrows (`get`, `contains_key`) before anything changes; then each account needs one short `get_mut`, one after the other."
  - "Order matters: if you debit the source before you know the target exists, the unknown-target test catches you."
  - "Since Rust 1.86, `HashMap::get_disjoint_mut([from, to])` returns both as `[Option<&mut Account>; 2]`. It panics if the keys are equal, so rule out `from == to` first."
time_limit_ms: 3000
```

```exercise
id: one-owner-for-every-book
title: "Make it idiomatic: one owner for every book"
prompt: |
  This reading list is a faithful port of a Python class. Every test passes. The reviewer's comments
  are the ones from the tracker in this lesson:

  - Every book has one owner, the shelf: no `Rc` and no `RefCell`. A method that changes a book says
    so with `&mut self`.
  - What the shelf keeps, it takes by value; what it hands out, it lends (`&Book`). Nothing inside
    the file copies a string or a book: no `.clone()`, `.cloned()`, `.to_string()`, `.to_owned()`,
    `.to_vec()`, `.into()`, `String::from` or `format!`.
  - Read-only parameters are borrowed as the least specific type that works (`&str`, `&[Book]`).
  - Iterate over the books, not over their indices: no `for i in 0..`.

  Keep every public function's name and keep the tests green. Done when clippy is quiet and none of
  the rules above matches.
languages: [rust]
starter:
  rust: |
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Debug, Clone, PartialEq)]
    pub struct Book {
        pub id: u32,
        pub title: String,
        pub author: String,
        pub pages: u32,
        pub read: bool,
    }

    pub struct Shelf {
        books: Vec<Rc<RefCell<Book>>>,
        next_id: u32,
    }

    impl Default for Shelf {
        fn default() -> Self {
            Shelf {
                books: Vec::new(),
                next_id: 1,
            }
        }
    }

    impl Shelf {
        pub fn add(&mut self, title: &str, author: &str, pages: u32) -> u32 {
            let id = self.next_id;
            self.next_id += 1;
            self.books.push(Rc::new(RefCell::new(Book {
                id,
                title: title.to_string(),
                author: author.to_string(),
                pages,
                read: false,
            })));
            id
        }

        fn find(&self, id: u32) -> Option<Rc<RefCell<Book>>> {
            for book in self.books.iter() {
                if book.borrow().id == id {
                    return Some(book.clone());
                }
            }
            None
        }

        pub fn mark_read(&self, id: u32) -> bool {
            match self.find(id) {
                Some(book) => {
                    book.borrow_mut().read = true;
                    true
                }
                None => false,
            }
        }

        pub fn is_read(&self, id: u32) -> Option<bool> {
            self.find(id).map(|book| book.borrow().read)
        }

        pub fn by_author(&self, author: &String) -> Vec<Book> {
            let mut found = Vec::new();
            for book in self.books.iter() {
                if book.borrow().author == *author {
                    found.push(book.borrow().clone());
                }
            }
            found
        }

        pub fn unread_pages(&self) -> u32 {
            let mut total = 0;
            for i in 0..self.books.len() {
                let book = self.books[i].borrow();
                if !book.read {
                    total += book.pages;
                }
            }
            total
        }
    }

    /// The book with the most pages; the first one if several tie.
    pub fn longest(books: &Vec<Book>) -> Option<Book> {
        let mut best: Option<&Book> = None;
        for i in 0..books.len() {
            if best.is_none() || books[i].pages > best.unwrap().pages {
                best = Some(&books[i]);
            }
        }
        best.cloned()
    }
test_file:
  rust: |
    use exercise::*;

    fn shelf() -> (Shelf, [u32; 3]) {
        let mut shelf = Shelf::default();
        let dune = shelf.add("Dune".into(), "Frank Herbert".into(), 412);
        let messiah = shelf.add("Dune Messiah".into(), "Frank Herbert".into(), 256);
        let left_hand = shelf.add(
            "The Left Hand of Darkness".into(),
            "Ursula K. Le Guin".into(),
            304,
        );
        (shelf, [dune, messiah, left_hand])
    }

    fn book(id: u32, pages: u32) -> Book {
        Book {
            id,
            title: format!("Book {id}"),
            author: "Anon".to_string(),
            pages,
            read: false,
        }
    }

    #[test]
    fn new_books_are_unread() {
        let (shelf, [dune, _, _]) = shelf();
        assert_eq!(shelf.is_read(dune), Some(false));
    }

    #[test]
    fn marking_a_book_read_changes_it() {
        let (mut shelf, [dune, _, _]) = shelf();
        assert!(
            shelf.mark_read(dune),
            "mark_read should report that the book exists"
        );
        assert_eq!(shelf.is_read(dune), Some(true));
    }

    #[test]
    fn an_unknown_book_is_neither_read_nor_unread() {
        let (mut shelf, _) = shelf();
        assert!(
            !shelf.mark_read(99),
            "mark_read(99) should report a missing book"
        );
        assert_eq!(shelf.is_read(99), None);
    }

    #[test]
    fn finds_books_by_author_in_shelf_order() {
        let (shelf, [dune, messiah, _]) = shelf();
        let author = "Frank Herbert".to_string();
        let ids: Vec<u32> = shelf.by_author(&author).iter().map(|b| b.id).collect();
        assert_eq!(ids, vec![dune, messiah]);
    }

    #[test]
    fn unread_pages_skip_books_already_read() {
        let (mut shelf, [_, messiah, _]) = shelf();
        assert_eq!(shelf.unread_pages(), 412 + 256 + 304);
        shelf.mark_read(messiah);
        assert_eq!(shelf.unread_pages(), 412 + 304);
    }

    #[test]
    fn longest_picks_the_most_pages_and_the_first_on_a_tie() {
        let books = vec![book(1, 120), book(2, 300), book(3, 300), book(4, 90)];
        assert_eq!(longest(&books).map(|b| b.id), Some(2));
        assert_eq!(longest(&Vec::new()).map(|b| b.id), None);
    }
forbid:
  - pattern: '\b(Rc|RefCell)\b'
    message: "Every book has one owner, the shelf: no `Rc` or `RefCell`."
  - pattern: '\.(clone|cloned|to_string|to_owned|to_vec|into)\(\)|String::from|format!'
    message: "Take ownership of what the shelf keeps and lend out what it holds: nothing in this file should copy a string or a book."
  - pattern: '\bin\s+0\s*\.\.'
    message: "Iterate over the books, not over their indices."
hints:
  - "Start with the struct: `books: Vec<Book>`. Then let the compiler tell you which methods need `&mut self`."
  - "`add` keeps `title` and `author`, so it should take `String`s. The tests pass `\"Dune\".into()`, which works for either signature."
  - "`by_author` can return `Vec<&Book>`; `longest` can take `&[Book]` and return `Option<&Book>`. For \"first on a tie\", `Iterator::max_by_key` is the wrong tool: it returns the last maximum. `reduce` lets you keep the earlier one."
time_limit_ms: 3000
```

## Senior signals

- You ask three questions of every value in a design (who owns it, who reads it and for how long, who changes it) and you can point to the part of each signature that answers them.
- You read E0382, E0502 and E0594 as those questions asked about one value at one line, and you answer the question rather than reaching for `.clone()`.
- You see `Rc<RefCell<_>>` as "the runtime will sort it out" written in Rust, and you replace it with one owner and keys or positions unless the data really has several owners.
- You take ownership of what a function keeps and borrow what it reads, citing C-CALLER-CONTROL, and you return borrowed views instead of copies.
- You know a `&self` method that mutates through a `RefCell` has a signature that lies, and that its borrow errors arrive as panics in production.
- You can say what the port costs, measured (here: 340 allocations and 9 µs for a query the rewrite answers in 0.2 µs), and that the stronger reason to rewrite is that the rewrite's signatures are true.

## Check yourself

```quiz
- q: |-
    What happens when you build this?

    ```rust fails
    struct Task {
        done: bool,
    }

    fn main() {
        let task = Task { done: false };
        let mut all = Vec::new();
        let mut mine = Vec::new();
        all.push(task);
        mine.push(task);
        println!("{} {}", all.len(), mine.len());
    }
    ```
  options: ["It fails with E0499: `task` is borrowed mutably twice", "It prints `1 1`, and each vector holds its own copy", "It prints `1 1`, and both vectors refer to the same task", "It fails with E0382: `task` was moved into `all`"]
  answer: 3
  explanation: >-
    Pushing by value moves the task into `all`, and `task` is unusable afterwards, so the second push is a use of a moved value. Sharing one object between two lists is Python's behaviour, and implicit copying is C++'s; Rust does neither unless you write `.clone()`, which the compiler suggests in a note. Nothing is borrowed here, so E0499 does not apply.
- q: |-
    What does this program do?

    ```rust
    use std::cell::RefCell;

    fn main() {
        let tags = RefCell::new(vec!["ops"]);
        for tag in tags.borrow().iter() {
            if *tag == "ops" {
                tags.borrow_mut().push("on-call");
            }
        }
        println!("{:?}", tags.borrow());
    }
    ```
  options: ["It compiles, then panics with `RefCell already borrowed`", "It compiles, then loops forever over the growing list", "It fails to compile with E0502 on `borrow_mut`", "It prints `[\"ops\", \"on-call\"]`, as Python would"]
  answer: 0
  explanation: >-
    The guard returned by `tags.borrow()` lives for the whole loop, so `borrow_mut()` inside it finds an active shared borrow and panics. The compiler cannot see this: `RefCell` moves the borrow check to run time, which is exactly why it compiles. The equivalent Python appends to a list it is iterating and prints both tags.
- q: |-
    A reviewer reads this method. Which change does the Rust API Guidelines' C-CALLER-CONTROL ask for?

    ```rust
    pub struct User {
        pub id: u64,
        pub name: String,
    }

    pub struct Users {
        users: Vec<User>,
    }

    impl Users {
        pub fn register(&mut self, name: &str) -> u64 {
            let id = self.users.len() as u64;
            self.users.push(User { id, name: name.to_string() });
            id
        }
    }
    ```
  options: ["Take `name: &String`, so callers with a `String` avoid a copy", "Return `&User`, so callers can read what was stored", "Take `name: String`, since `register` keeps the name", "Nothing: a `&str` parameter is always the best choice"]
  answer: 2
  explanation: >-
    `register` stores the name, so it needs ownership. Borrowing and then copying forces an allocation on every caller, even one holding a `String` it was about to drop; taking `String` lets that caller move it in and lets a caller that wants to keep its copy clone it, visibly, at the call site. `&String` is strictly worse than `&str` (clippy's `ptr_arg`), and `&str` is the right choice only for parameters a function reads and does not keep.
- q: >-
    On the measured workload, the port's `open_for` took about 9 µs per call, the Python original about 1 µs and the rewrite about 0.2 µs. What explains the port being slower than Python?
  options: ["Each `RefCell` borrow check costs more than a Python attribute read", "Building a new `String` for the assignee argument dominates the call", "Rust's default SipHash hashing is slower than Python's dict lookup", "It deep-copies every open task, where Python returns references"]
  answer: 3
  explanation: >-
    The port returns `Vec<Task>`, so each of the 67 open tasks is cloned with its title, assignee and tags: 340 allocations per call. Python's list comprehension copies 67 references. The rewrite returns `Vec<&Task>`, which is Python's behaviour with the compiler checking that the references stay valid. A `RefCell` check is a flag test, and one small `String` or one hash lookup is a rounding error next to 340 allocations.
- q: >-
    In the port, which method lets code outside the tracker leave `by_assignee` inconsistent with the tasks it indexes?
  options: ["`add`, which borrows the tags as `&Vec<String>`", "`find`, which returns an `Rc<RefCell<Task>>` handle", "`open_for`, which takes the assignee as a `String`", "`titles_tagged`, which loops over indices"]
  answer: 1
  explanation: >-
    A caller holding the `Rc<RefCell<Task>>` from `find` (or from `add`) can call `borrow_mut()` and change `assignee`, and the tracker never hears about it, so the index still files the task under the old name. That is the Python design's bug, ported faithfully. Returning `Option<&Task>` lets callers read and nothing more, so every change goes through a tracker method that can keep the index right. The other three are cost and style problems, not invariant breaks.
```
