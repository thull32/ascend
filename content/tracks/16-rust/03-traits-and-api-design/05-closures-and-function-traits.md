---
slug: closures-and-function-traits
title: "Closures and the function traits: Fn, FnMut, FnOnce and what a callback costs"
description: Read a closure as the struct the compiler builds for it, ask for the weakest of Fn, FnMut and FnOnce, choose between impl Fn, generics, &dyn Fn and Box<dyn Fn> with the call cost measured, return and store closures with the right Send and 'static bounds, pass functions and method paths, use ? inside closures, and know when a one-method trait beats a callback.
minutes: 50
difficulty: medium
tags: [rust, closures, fn-traits, callbacks, api-design, languages]
---
A deploy tool in Python registers handlers for events and retries flaky operations:

```python
handlers = []


def on(handler):
    handlers.append(handler)


def retry(attempts, op):
    for i in range(attempts):
        try:
            return op()
        except Busy:
            if i == attempts - 1:
                raise


calls = 0


def flaky():
    global calls
    calls += 1
    if calls < 3:
        raise Busy()
    return 42


for name in ["audit", "metrics"]:
    on(lambda event: print(name, event))  # both handlers print "metrics"
```

Python closures capture *variables*, not values: both lambdas read `name` when they run, after the loop has finished, so both print `metrics` (the "late binding" surprise). Changing a captured variable needs `nonlocal` or `global`. A function is an object like any other, so `retry` and `on` accept anything callable and never say what they will do with it.

Here is the same tool in the first month of Rust. It compiles and prints what it should:

```rust
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Calls `op` up to `attempts` times, until it succeeds.
pub fn retry<T, E>(attempts: u32, op: &dyn Fn() -> Result<T, E>) -> Result<T, E> {
    let mut last = op();
    for _ in 1..attempts {
        if last.is_ok() {
            break;
        }
        last = op();
    }
    last
}

pub type Handler = Box<dyn Fn(&str)>;

/// Calls every handler with each event.
#[derive(Default)]
pub struct Events {
    handlers: Vec<Handler>,
}

impl Events {
    pub fn on(&mut self, handler: Handler) {
        self.handlers.push(handler);
    }

    pub fn emit(&self, event: &str) {
        for handler in &self.handlers {
            handler(event);
        }
    }
}

fn main() {
    // `Fn` will not let the closure change `calls`, so it goes in a Cell.
    let calls = Cell::new(0);
    let answer = retry(3, &|| {
        calls.set(calls.get() + 1);
        if calls.get() < 3 { Err("busy") } else { Ok(42) }
    });
    println!("{answer:?} after {} calls", calls.get());

    // The handler must be 'static, so the log is shared through Rc<RefCell<_>>.
    let log = Rc::new(RefCell::new(Vec::new()));
    let log2 = log.clone();
    let mut events = Events::default();
    events.on(Box::new(move |e| log2.borrow_mut().push(e.to_string())));
    events.emit("deploy started");

    let tags: Vec<String> = " web, api ,db"
        .split(',')
        .map(|s| s.trim())
        .map(|s| s.to_string())
        .collect();
    println!("{:?} {tags:?}", log.borrow());
}
```

```text
Ok(42) after 3 calls
["deploy started"] ["web", "api", "db"]
```

A reviewer leaves four comments.

1. **`retry` asks for more than it needs.** `Fn` means "callable through a shared reference, possibly from several places at once". `retry` calls `op` from one place, one call at a time, so `FnMut` is enough, and with it the caller can write `calls += 1` instead of reaching for a `Cell`. Every `Cell` and `RefCell` around a counter is a symptom of a bound that is too strong.
2. **`&dyn Fn` for a callback that is called and dropped.** It forces every call through a vtable and stops the compiler inlining the closure into the loop. A generic parameter costs nothing at run time.
3. **The handlers cannot leave this thread.** `Box<dyn Fn(&str)>` is not `Send`, so an `Events` cannot move into a spawned task, and the `Rc<RefCell<_>>` that the `'static` requirement pushed the caller into is not `Send` either. A handler that only appends to its own log wants `FnMut + Send`.
4. **`.map(|s| s.trim())` is a closure that only calls a method.** Pass the method: `.map(str::trim)`. Clippy's pedantic group says so.

## The idiom: ask for what you will do with the closure

```rust
/// Calls `op` up to `attempts` times, until it succeeds.
pub fn retry<T, E>(attempts: u32, mut op: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    let mut last = op();
    for _ in 1..attempts {
        if last.is_ok() {
            break;
        }
        last = op();
    }
    last
}

/// A stored handler: any closure that may change its own state and can move
/// to another thread with the bus.
type Handler = Box<dyn FnMut(&str) + Send>;

/// Calls every handler with each event.
#[derive(Default)]
pub struct Events {
    handlers: Vec<Handler>,
}

impl Events {
    pub fn on(&mut self, handler: impl FnMut(&str) + Send + 'static) {
        self.handlers.push(Box::new(handler));
    }

    pub fn emit(&mut self, event: &str) {
        for handler in &mut self.handlers {
            handler(event);
        }
    }
}

#[tokio::main]
async fn main() {
    let mut calls = 0;
    let answer = retry(3, || {
        calls += 1;
        if calls < 3 { Err("busy") } else { Ok(42) }
    });
    println!("{answer:?} after {calls} calls");

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut events = Events::default();
    let mut seen = 0;
    events.on(move |e| {
        seen += 1;
        let _ = tx.send(format!("#{seen} {e}"));
    });
    // The bus, handlers and all, can move into a task.
    let task = tokio::spawn(async move {
        events.emit("deploy started");
        events.emit("deploy finished");
    });
    task.await.expect("the emitting task should not panic");
    while let Some(line) = rx.recv().await {
        println!("{line}");
    }

    let tags: Vec<&str> = " web, api ,db".split(',').map(str::trim).collect();
    println!("{tags:?}");
}
```

```text
Ok(42) after 3 calls
#1 deploy started
#2 deploy finished
["web", "api", "db"]
```

The two signatures now say two different things, and both are the truth. `retry` takes `impl FnMut`: it will call the closure repeatedly, from one place, and drop it before returning, so the closure may borrow anything, mutably. `on` takes `impl FnMut(&str) + Send + 'static` and boxes it: it keeps the closure, so the closure must own what it uses (`'static`), may be called many times and change its own state (`FnMut`), and may travel to another thread with the bus (`Send`). The counter lives inside the handler, and the log became a channel, which is `Send`.

## A closure is a struct the compiler writes for you

The Rust Reference ("Closure types") describes a closure expression as producing a value of a unique, anonymous type that holds its captured variables, roughly a struct with one field per capture. Here is one closure and the struct it amounts to, written out by hand:

```rust
use std::mem::size_of_val;

/// What the compiler generates for `count_big` below, written out by hand.
/// The compiler also implements `FnMut` (and `FnOnce`) for its version;
/// stable Rust does not let user code implement the function traits.
struct CountBig<'a> {
    threshold: &'a u32, // read only: captured by shared reference
    hits: &'a mut u32,  // mutated: captured by unique reference
}

impl CountBig<'_> {
    fn call_mut(&mut self, x: u32) {
        if x > *self.threshold {
            *self.hits += 1;
        }
    }
}

fn main() {
    let threshold = 10;
    let mut hits = 0;

    let mut count_big = |x: u32| {
        if x > threshold {
            hits += 1;
        }
    };
    for x in [5, 12, 30] {
        count_big(x);
    }
    println!("closure: {} bytes", size_of_val(&count_big));

    let mut by_hand = CountBig {
        threshold: &threshold,
        hits: &mut hits,
    };
    for x in [5, 12, 30] {
        by_hand.call_mut(x);
    }
    println!("struct: {} bytes", size_of_val(&by_hand));
    println!("hits = {hits}");

    let owned = move |x: u32| x > threshold; // a copy of the u32
    let nothing = |x: u32| x > 10; // captures nothing
    println!("move closure: {} bytes", size_of_val(&owned));
    println!("non-capturing: {} bytes", size_of_val(&nothing));
}
```

```text
closure: 16 bytes
struct: 16 bytes
hits = 4
move closure: 4 bytes
non-capturing: 0 bytes
```

The closure and the struct are the same size because they are the same thing: two references, eight bytes each on x86-64. A closure that captures nothing is a zero-sized type, which is why passing one to a generic function costs nothing at all. Three facts follow from the struct picture, and they explain most closure errors.

**Captures are inferred from use, field by field.** The Reference ("Closure types", "Capture modes") gives the order the compiler tries: by shared reference, then by unique reference, then by mutable reference, then by value, picking the first mode compatible with how the body uses the value. `count_big` reads `threshold`, so it holds `&u32`; it increments `hits`, so it holds `&mut u32`. A body that moves a captured value out (passes it by value to a function, returns it, drops it) captures it by value. Trace it for `count_big` called on `[5, 12, 30]`:

| Call | `x` | `x > *threshold` | `*hits` after |
|---|---|---|---|
| 1 | 5 | false | 0 |
| 2 | 12 | true | 1 |
| 3 | 30 | true | 2 |

(The hand-written struct then adds two more, which is why the program prints 4.) While `count_big` is alive it holds `&mut hits`, so the borrow checker treats `hits` as mutably borrowed for that time, exactly as it would for the struct. Python's late binding cannot happen: a closure that borrows a loop variable cannot outlive the iteration, so the compiler makes you copy or move the value in.

**`move` changes how, not how often.** `move` forces every capture to be by value: `owned` above holds a copy of `threshold` (4 bytes), not a reference to it. It is what you write when the closure must outlive the scope it was made in: returned from a function, stored in a struct, sent to a task (as in `spawn_blocking(move || hash_sync(&password))`, which [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) reads in this app's login path). It does not decide which function traits the closure implements. A `move` closure that only reads its captures is `Fn` and can be called any number of times; `move` moves values *into* the closure, and only moving a value *out of* the closure body makes it `FnOnce`.

**Since edition 2021, closures capture fields, not whole variables.** The closure below captures only `job.attempts`, so `job.name` can still be borrowed beside it:

```rust
struct Job {
    name: String,
    attempts: u32,
}

fn main() {
    let mut job = Job {
        name: "nightly-export".to_string(),
        attempts: 0,
    };
    let mut bump = || job.attempts += 1; // edition 2021+: captures only `job.attempts`
    let name = &job.name; // so the rest of `job` is still free to borrow
    bump();
    bump();
    println!("{name}: {} attempts", job.attempts);
}
```

```text
nightly-export: 2 attempts
```

Compiled as edition 2018, the same file fails with `error[E0502]: cannot borrow job.name as immutable because it is also borrowed as mutable`, pointing at `|| job.attempts += 1` as "first borrow occurs due to use of `job` in closure". The Edition Guide's chapter "Disjoint capture in closures" describes the change and its side effects: a closure that takes ownership of one field now leaves the rest of the variable outside, so values can be dropped at different times than in older code, and whether a closure is `Send` or `Clone` can change.

## `Fn`, `FnMut` and `FnOnce`, from both sides

The three traits differ in the receiver of their call method, which is exactly the struct picture: `FnOnce::call_once(self, …)` consumes the closure, `FnMut::call_mut(&mut self, …)` needs unique access, `Fn::call(&self, …)` needs only shared access. They form a hierarchy: `Fn` is a subtrait of `FnMut`, which is a subtrait of `FnOnce`. Every closure implements `FnOnce`; one that does not move anything out also implements `FnMut`; one that also does not mutate anything implements `Fn`.

**As the author of a function that takes a closure, ask for the weakest trait you can.** The weakest bound accepts the most closures:

| You will call it | Ask for | Standard-library precedent |
|---|---|---|
| At most once | `FnOnce` | `Option::map`, `Option::unwrap_or_else`, `thread::spawn`, `Entry::or_insert_with` |
| Many times, one call at a time | `FnMut` | `Iterator::map`, `Iterator::filter`, `Vec::retain`, `slice::sort_by_key` |
| From several places at once, or through `&self` | `Fn` | rayon's `ParallelIterator::map` (called from many threads, so `Fn + Sync + Send`) |

The standard library is consistent about it: `Option::map` runs its closure at most once, so it accepts closures that move their captures out; `Iterator::map` runs its closure once per item, so it accepts closures that count; rayon calls the same closure on several threads at the same time, so it needs `Fn`, plus `Sync`.

**As the author of a closure, know what makes it weaker.** Mutating a capture makes it `FnMut` only. Asking for `Fn` from a closure written inline produces E0596, with the fix in the message:

```rust fails
/// Runs `f` once per item. Asks for `Fn`, though it never needs to share `f`.
fn for_each_item(items: &[&str], f: impl Fn(&str)) {
    for item in items {
        f(item);
    }
}

fn main() {
    let mut seen = Vec::new();
    for_each_item(&["a", "b"], |item| seen.push(item.to_string()));
    println!("{seen:?}");
}
```

```text
error[E0596]: cannot borrow `seen` as mutable, as it is a captured variable in a `Fn` closure
  --> examples/e0525.rs:10:39
   |
 2 | fn for_each_item(items: &[&str], f: impl Fn(&str)) {
   |                                     ------------- change this to accept `FnMut` instead of `Fn`
...
 9 |     let mut seen = Vec::new();
   |         -------- `seen` declared here, outside the closure
10 |     for_each_item(&["a", "b"], |item| seen.push(item.to_string()));
   |     -------------              ------ ^^^^ cannot borrow as mutable
   |     |                          |
   |     |                          in this closure
   |     expects `Fn` instead of `FnMut`
```

Moving a captured value out of the body makes it `FnOnce` only. When the closure is bound to a variable first, the compiler infers its traits from the body and then reports the mismatch at the call, as E0525:

```rust fails
/// Calls `done` with the report when the job finishes.
fn run_job(mut done: impl FnMut(String)) {
    done("3 rows imported".to_string());
}

fn main() {
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let audit_trail = vec!["started".to_string()];
    let finish = move |report| {
        let mut trail = audit_trail; // moves the captured Vec out of the closure
        trail.push(report);
        tx.send(trail.join(", ")).unwrap();
    };
    run_job(finish);
    println!("{}", rx.recv().unwrap());
}
```

```text
error[E0525]: expected a closure that implements the `FnMut` trait, but this closure only implements `FnOnce`
  --> examples/e0525b.rs:9:18
   |
 9 |     let finish = move |report| {
   |                  ^^^^^^^^^^^^^ this closure implements `FnOnce`, not `FnMut`
10 |         let mut trail = audit_trail; // moves the captured Vec out of the closure
   |                         ----------- closure is `FnOnce` because it moves the variable `audit_trail` out of its environment
...
14 |     run_job(finish);
   |     ------- ------ the requirement to implement `FnMut` derives from here
   |     |
   |     required by a bound introduced by this call
```

Written inline instead, the same closure gets E0507, "cannot move out of `audit_trail`, a captured variable in an `FnMut` closure". Either way the question is the same: does `run_job` call `done` more than once? It does not, so the bound should be `FnOnce`, and then both versions compile. (The alternative fix, `audit_trail.clone()` inside the body, keeps the bound and pays for a copy on every call.)

## Taking a closure: four spellings

| Parameter | Dispatch | Accepts | Use it when |
|---|---|---|---|
| `f: impl FnMut(u64) -> u64` | Static: one copy of the function per closure type, inlined | Any closure, function or method path, by value | The default for a callback you call and drop |
| `<F: FnMut(u64) -> u64>(f: F)` | The same | The same | You need to name `F` (in a `where` clause, a second parameter of the same type, or a turbofish) |
| `f: &mut dyn FnMut(u64) -> u64` | Dynamic, through a vtable | A reference to any of them | The function is large or recursive and you want one compiled copy, not one per caller |
| `f: Box<dyn FnMut(u64) -> u64 + Send>` | Dynamic | Owned, heap-allocated | You store it, or store many different closures in one collection |

The first two are the same mechanism; the [generics lesson](/learn/rust/traits-and-api-design/traits-generics-and-dyn) covers `impl Trait` in argument position and what monomorphisation costs in build time. For closures the run-time side is easy to measure. A sum over 10,000 `u64`s, calling `|x| x * 3 + offset` once per element, best of seven rounds of 200 passes (Rust 1.98.1, `--release`, Ryzen 9 9950X3D under WSL2; three runs agreed to within 0.03 ns):

| How the closure is reached | Time per call |
|---|---|
| Generic parameter (`F: Fn(u64) -> u64`) | 0.18 ns |
| Function pointer (`fn(u64) -> u64`), hidden from the optimiser | 0.72 ns |
| `&dyn Fn(u64) -> u64` pointing at the same closure | 0.72 ns |

The generic version is four times faster because the compiler inlined the closure into the loop and vectorised it: the call disappeared. The function pointer and the trait object cost the same, because both are an indirect call the optimiser cannot see through. (When it *can* see which function a pointer holds, it inlines that too, which is why the benchmark hides the pointer behind `std::hint::black_box`.) A nanosecond per call matters in a loop over millions of items and nowhere else: a handler that runs once per request can be boxed without a second thought.

## Returning a closure

`impl Fn(u64) -> u64` in return position hides the closure's unnameable type, without allocating. Two things bite. First, a returned closure outlives the function's locals, so it must own its captures:

```rust fails
/// A predicate for "more than `limit` requests in the window".
pub fn over_limit(limit: u32) -> impl Fn(u32) -> bool {
    |count| count > limit
}

fn main() {
    let check = over_limit(100);
    println!("{}", check(150));
}
```

```text
error[E0373]: closure may outlive the current function, but it borrows `limit`, which is owned by the current function
 --> examples/e0373.rs:3:5
  |
3 |     |count| count > limit
  |     ^^^^^^^         ----- `limit` is borrowed here
  |     |
  |     may outlive borrowed value `limit`
  |
(the note and the `move` suggestion trimmed)
```

The fix is `move |count| count > limit`. Second, every closure has its own type, so two branches that return different closures do not have one return type, even when the closures look identical:

```rust fails
/// A discount rule from configuration: "percent" or "fixed".
pub fn discount(kind: &str, value: u64) -> impl Fn(u64) -> u64 {
    if kind == "percent" {
        move |cents| cents - cents * value / 100
    } else {
        move |cents: u64| cents.saturating_sub(value)
    }
}

fn main() {
    println!("{}", discount("percent", 10)(2_000));
}
```

```text
error[E0308]: `if` and `else` have incompatible types
(the source drawing trimmed)
  = note: expected closure `{closure@examples/two_closures.rs:4:9: 4:21}`
             found closure `{closure@examples/two_closures.rs:6:9: 6:26}`
  = note: no two closures, even if identical, have the same type
  = help: consider boxing your closure and/or using it as a trait object
```

(The `: u64` on the second closure is needed: without it, rustc first stops with E0282, because a closure in the `else` branch does not get its parameter type from the return type.) There are two fixes, and the compiler offers only the first. `Box<dyn Fn(u64) -> u64>` as the return type, with each branch boxed, is right when the set of closures is open: plugins, rules loaded from somewhere. When the set is closed (two kinds of discount), one closure that matches inside, or an enum with an `apply` method, keeps a single type, no allocation and a type you can `Debug` and compare; the generics lesson makes the same argument for enums over trait objects.

## Storing callbacks

A struct that keeps a callback has two shapes:

- **A generic parameter**: `struct Button<F: FnMut()> { on_click: F }`. No allocation and no indirection, but every `Button` with a different closure is a different type, the parameter spreads to every struct that holds a `Button`, and a `Vec<Button<_>>` can hold only one kind of closure.
- **A boxed trait object**: `on_click: Box<dyn FnMut() + Send>`. One type for every button, any number of different closures in one `Vec`, at the cost of an allocation per callback and an indirect call.

For a stored callback the box is usually the better trade, because the generic parameter's cost lands on every user's types; the generic form suits small adaptors that live inside one expression, which is why iterator adaptors such as `Map<I, F>` are generic over their closure.

A stored callback needs two bounds that a called-and-dropped one does not. **`'static`**: `Box<dyn FnMut()>` means `Box<dyn FnMut() + 'static>`, so the closure may not borrow anything shorter-lived than the box; in practice, it owns its captures (`move`). **`Send`**, when the owner might move to another thread. Leave it off and the first user who spawns a task with your type finds out:

```rust fails
pub struct Scheduler {
    jobs: Vec<Box<dyn FnMut()>>,
}

impl Scheduler {
    pub fn add(&mut self, job: impl FnMut() + 'static) {
        self.jobs.push(Box::new(job));
    }

    pub fn run_all(&mut self) {
        for job in &mut self.jobs {
            job();
        }
    }
}

#[tokio::main]
async fn main() {
    let mut scheduler = Scheduler { jobs: Vec::new() };
    scheduler.add(|| println!("rotate logs"));
    tokio::spawn(async move { scheduler.run_all() }).await.unwrap();
}
```

```text
error: future cannot be sent between threads safely
   --> examples/spawn_send.rs:21:5
    |
 21 |     tokio::spawn(async move { scheduler.run_all() }).await.unwrap();
    |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ future created by async block is not `Send`
    |
    = help: the trait `Send` is not implemented for `(dyn FnMut() + 'static)`
note: captured value is not `Send`
(the note pointing at `scheduler` and the one for tokio::spawn's `Send` bound trimmed)
```

A trait object is `Send` only if it says so, because the compiler cannot see which closure is inside. The fix is `Box<dyn FnMut() + Send>` in the field and `impl FnMut() + Send + 'static` in `add`. Adding `+ Send` later is a breaking change for every caller whose closure is not `Send` (the [modules and semver lesson](/learn/rust/traits-and-api-design/modules-visibility-and-semver) lists it among the changes nobody expects), so decide when you first publish the type. Add `+ Sync` only if the owner is shared between threads by reference and calls the callback through `&self`, which with `FnMut` it cannot. (The [concurrency module](/learn/rust/concurrency-and-async/fearless-concurrency-for-real) covers what `Send` and `'static` prove for `thread::spawn`.)

## Functions and method paths are closures too

Every function item has its own zero-sized type that implements all three function traits, so a function can go anywhere a closure can. A function pointer type, `fn(u64) -> u64`, is one concrete type for every function with that signature; a closure that captures nothing coerces to it. Use `fn` pointers for tables of plain functions (a command dispatcher, a list of validators) where the closures would add nothing and a single type is convenient.

When a closure only forwards its argument, pass the function or method itself: `.map(str::trim)`, `.filter(Option::is_some)` on owned `Option`s, `.map(String::from)`, `.map(Order::total)`. Clippy has two lints for it: `redundant_closure` (`style`, on by default) for a closure around a function, and `redundant_closure_for_method_calls` (`pedantic`) for a closure around a method call; on clippy 0.1.98, `.map(|s| parse_port(s))` warned by default and `.map(|s| s.trim())` only under `pedantic`. Neither fires when the closure does real work, including the work of dereferencing: `.filter(|p| p.is_some())` on an iterator of `&&Option<u16>` stayed quiet, because `Option::is_some` takes `&Option`, not `&&Option`.

## Closures and `?`

`?` returns from the innermost function, and a closure body is a function. So `?` inside a closure returns from the closure, not from the function around it:

```rust fails
use std::num::ParseIntError;

pub fn total_ms(raw: &str) -> Result<u64, ParseIntError> {
    let mut total = 0;
    raw.split(',').for_each(|part| {
        total += part.trim().parse::<u64>()?;
    });
    Ok(total)
}

fn main() {
    println!("{:?}", total_ms("120, 80, 15"));
}
```

```text
error[E0277]: the `?` operator can only be used in a closure that returns `Result` or `Option` (or another type that implements `FromResidual`)
 --> examples/question.rs:6:44
  |
5 |     raw.split(',').for_each(|part| {
  |                             ------ this function should return `Result` or `Option` to accept `?`
6 |         total += part.trim().parse::<u64>()?;
  |                                            ^ cannot use the `?` operator in a closure that returns `()`
```

The fixes make the closure return a `Result` and let a consumer that understands `Result` stop at the first error:

```rust
use std::num::ParseIntError;

/// `Sum` is implemented for `Result`: it stops at the first `Err`.
pub fn total_ms(raw: &str) -> Result<u64, ParseIntError> {
    raw.split(',').map(|part| part.trim().parse::<u64>()).sum()
}

/// A side effect per item: `try_for_each` stops at the first `Err`.
pub fn record_all(raw: &str, seen: &mut Vec<u64>) -> Result<(), ParseIntError> {
    raw.split(',').try_for_each(|part| {
        seen.push(part.trim().parse()?); // returns from the closure
        Ok(())
    })
}

fn main() {
    println!("{:?}", total_ms("120, 80, 15"));
    println!("{:?}", total_ms("120, 8O, 15"));
    let mut seen = Vec::new();
    let outcome = record_all("1, 2, x, 4", &mut seen);
    println!("{outcome:?} after {seen:?}");
}
```

```text
Ok(215)
Err(ParseIntError { kind: InvalidDigit })
Err(ParseIntError { kind: InvalidDigit }) after [1, 2]
```

`collect::<Result<Vec<_>, _>>()`, `sum`, `product` and `try_for_each` all short-circuit; [errors as values](/learn/rust/errors-and-types/errors-as-values) traced the `collect` version. When the body grows a second `?` and a `continue`, a `for` loop in the function body is clearer, and `?` there returns from the function, as the reader expects.

## Async closures, briefly

Since Rust 1.85, `async || { … }` is a closure that returns a future, with three matching traits in the prelude: `AsyncFn`, `AsyncFnMut` and `AsyncFnOnce`. The release announcement ("Announcing Rust 1.85.0 and Rust 2024") names the two problems they solve: a closure returning an `async` block could not let that future borrow the closure's captures, and higher-ranked signatures (a callback taking a reference) could not be written with `Fn` plus `Future`. The rule for choosing among the three is the one above, applied to how often you await the call. The [async traits lesson](/learn/rust/concurrency-and-async/async-traits-and-lifetimes) works through a retry helper that fails the old way and compiles with `impl AsyncFnMut`; for new APIs that take async callbacks, use these bounds instead of `F: Fn() -> Fut`.

## A callback or a trait

A closure parameter is the lightest extension point: nothing to name, nothing to implement. It stops being the right one when the behaviour has a name worth documenting, more than one operation, or state and configuration of its own. Tower draws the line clearly. Its `Service` trait has two methods (`poll_ready`, for backpressure, and `call`) and three associated types (`Response`, `Error`, `Future`): a middleware or a client is a type with fields, a name in error messages and docs, and other traits implemented beside it. For the common case of "this async function is my service", `tower::service_fn` wraps a closure:

```rust
use std::convert::Infallible;
use tower::{Service, ServiceExt, service_fn};

#[tokio::main]
async fn main() -> Result<(), Infallible> {
    // A closure returning a future, wrapped as a `Service`.
    let mut greet =
        service_fn(|name: String| async move { Ok::<_, Infallible>(format!("hello, {name}")) });
    let reply = greet.ready().await?.call("ada".to_string()).await?;
    println!("{reply}");
    Ok(())
}
```

```text
hello, ada
```

`ServiceFn` (tower 0.5.3) is a struct holding the closure, with a `Service` impl whose `poll_ready` is always ready and whose `call` calls the closure; it requires `FnMut`, because `Service::call` takes `&mut self`. That is the pattern to copy: define the trait for the real abstraction, and offer a closure adapter for the one-line case. The standard library does the same with `Iterator` and `iter::from_fn`, and Go does it with `http.Handler` and `http.HandlerFunc` (the [Go composition lesson](/learn/go/the-go-way/composition-over-inheritance) builds one).

Prefer a trait when:

- the callback is part of a published API and deserves documentation of its own contract;
- there are two or more operations that belong together (open and close, call and readiness);
- implementors carry state or configuration that callers construct and inspect;
- you expect to add methods later (with default bodies), which a closure cannot grow.

Prefer a closure when the behaviour is one call, local to one use, and the caller would otherwise define a type just to implement a method once.

## What the community settled on, and where it still argues

Settled, and visible in every standard-library signature: ask for `FnOnce`, then `FnMut`, then `Fn`, in that order of preference; take callbacks you call and drop generically; box the ones you store; pass functions and method paths where a closure only forwards. The Rust Programming Language's "Closures" section ("Moving Captured Values Out of Closures") teaches the same three traits from the caller's side with `unwrap_or_else` and `sort_by_key`.

Two arguments are live.

**`impl Fn` or a named generic in argument position.** `impl FnMut(u64) -> u64` reads better and is what this course writes by default. The case for `<F: FnMut(u64) -> u64>` is that callers can name `F` with a turbofish, and that a library can later add a second use of `F` without changing the signature's shape. For public library functions that callers may want to specify explicitly, name the parameter; elsewhere, `impl`.

**Generic or boxed stored callbacks.** One school makes stored callbacks type parameters to avoid the allocation and keep inlining; the other boxes by default because type parameters leak into every user's types and error messages. The cost of the box, measured above, is under a nanosecond per call plus one allocation per registration. This course boxes stored callbacks unless a profile says otherwise, and keeps generics for callbacks that are called and dropped.

## When to break the rule

- **Recursive or very large generic functions** called with many different closures: take `&mut dyn FnMut` to compile one copy (the cost is the indirect call, measured above).
- **Callback tables** of plain functions: `fn` pointers, or an enum, rather than boxed closures.
- **`Fn` where you only need `FnMut`**, when you deliberately keep the right to call the closure from several threads in a later version without a breaking change. Tightening `FnMut` to `Fn` later breaks callers; loosening never does.
- **A `Cell` in a closure** is fine when the API genuinely needs `Fn` (rayon, a callback shared behind `Arc`); use an atomic if the callback crosses threads.

## How it fails in production

**Symptom: a service built on your crate fails to compile after it moves work into `tokio::spawn`, with "future cannot be sent between threads safely" pointing at your type.** Diagnosis: a stored `Box<dyn Fn…>` without `+ Send`. Fix: add `Send` to the trait object and to the registration method's bound; it is a breaking change for callers whose callbacks hold an `Rc`, so it belongs in the first release.

**Symptom: memory grows by a few megabytes an hour and never returns.** Diagnosis: event handlers registered per request (`events.on(move |e| …)` inside a handler), each capturing an `Arc` to the request's state, and never removed: the bus owns every closure, and every closure owns what it captured. Heap profiles show the captured types, not "closures", which is why it takes a while to find. Fix: return a subscription handle from `on` whose `Drop` unregisters the handler, or scope handlers to a request object that is dropped with the request.

**Symptom: a panic, `RefCell already borrowed`, the first time a handler reacts to an event by registering another handler (or emitting an event).** Diagnosis: the habit's design taken one step further. The handler list lives in `Rc<RefCell<Vec<Handler>>>` so that handlers can reach the bus; the dispatch loop holds a `borrow()` while it calls each handler, and the handler's `borrow_mut()` panics at run time (reproduced here at the `bus.borrow_mut()` inside the handler). Tests passed because none of them re-entered. Fix: make re-entry impossible instead of checked: `emit(&mut self)` with handlers that cannot see the bus, and handlers that want to cause more events push them to a queue (or channel) that the bus drains after the loop.

## What a reviewer flags

- **A bound stronger than the calls need**: `Fn` for a callback called sequentially, `FnMut` for one called once. Ask for the weakest.
- **`Cell`, `RefCell` or `Arc<Mutex<_>>` around a counter or a log that a closure updates.** Usually the symptom of a `Fn` bound that should be `FnMut`.
- **`&dyn Fn` or `Box<dyn Fn>` for a callback that is called and dropped.** Take `impl FnMut(…)`.
- **A stored trait object without `+ Send`** in a type that might move to a task.
- **`.clone()` of a captured value inside a closure body** to satisfy `FnMut`, when the closure runs once. The bound should be `FnOnce`.
- **`|x| foo(x)` and `|s| s.trim()`.** Pass `foo` and `str::trim`.
- **`?` inside `for_each`**, or an `Option` collected and then checked. Use `try_for_each` or `collect::<Result<_, _>>()`.
- **A public API that takes three closures for one concept** (`on_start`, `on_item`, `on_end`). A trait, with default methods, documents the contract and can grow.

## Exercises

```exercise
id: callbacks-that-ask-for-less
title: "Fix it: a job runner whose callbacks ask for too much"
prompt: |
  `retry` and `Job` were written with `Fn` everywhere, and the code that uses them does not
  compile: a retried operation that counts its own attempts, a step that keeps state between
  attempts, a completion callback that sends the report through a `oneshot` channel (whose
  `send` consumes the sender), and a job moved into a spawned task.

  Change the bounds, the stored types and whatever code they force, so that each callback is
  asked for exactly what the runner does with it: how many times it is called, whether it is kept,
  and whether the job may move to another thread. Keep the public method names and argument
  order. Do not wrap state in `Cell`, `RefCell` or a `Mutex` to satisfy a bound, and do not
  implement `Send` by hand.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    /// What a finished job reports.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Report {
        pub job: String,
        pub succeeded: usize,
        pub failed: usize,
    }

    /// Calls `op` up to `attempts` times, until it returns `Ok`.
    pub fn retry<T, E>(attempts: u32, op: impl Fn() -> Result<T, E>) -> Result<T, E> {
        let mut last = op();
        for _ in 1..attempts {
            if last.is_ok() {
                break;
            }
            last = op();
        }
        last
    }

    type Step = Box<dyn Fn() -> Result<(), String>>;
    type Done = Box<dyn Fn(&Report)>;

    /// A named list of steps, each retried up to three times, and a callback
    /// told the outcome when the job has run.
    pub struct Job {
        name: String,
        steps: Vec<Step>,
        on_done: Option<Done>,
    }

    impl Job {
        pub fn new(name: &str) -> Self {
            Job {
                name: name.to_string(),
                steps: Vec::new(),
                on_done: None,
            }
        }

        #[must_use]
        pub fn step(mut self, step: impl Fn() -> Result<(), String> + 'static) -> Self {
            self.steps.push(Box::new(step));
            self
        }

        #[must_use]
        pub fn on_done(mut self, callback: impl Fn(&Report) + 'static) -> Self {
            self.on_done = Some(Box::new(callback));
            self
        }

        /// Runs every step once, retrying each up to three times.
        pub fn run(self) -> Report {
            let mut report = Report {
                job: self.name.clone(),
                succeeded: 0,
                failed: 0,
            };
            for step in &self.steps {
                match retry(3, step) {
                    Ok(()) => report.succeeded += 1,
                    Err(_) => report.failed += 1,
                }
            }
            if let Some(callback) = &self.on_done {
                callback(&report);
            }
            report
        }
    }
test_file:
  rust: |
    use exercise::*;
    use tokio::sync::oneshot;

    #[test]
    fn retry_lets_the_operation_count_its_own_attempts() {
        let mut attempts = 0;
        let result = retry(5, || {
            attempts += 1;
            if attempts < 3 {
                Err("busy")
            } else {
                Ok(attempts)
            }
        });
        assert_eq!(result, Ok(3), "the third attempt should succeed");
        assert_eq!(attempts, 3, "retry should stop after the first success");
    }

    #[test]
    fn retry_returns_the_last_error_when_every_attempt_fails() {
        let mut attempts = 0;
        let result: Result<(), String> = retry(2, || {
            attempts += 1;
            Err(format!("attempt {attempts} failed"))
        });
        assert_eq!(result, Err("attempt 2 failed".to_string()));
    }

    #[test]
    fn a_step_may_keep_state_between_attempts() {
        let mut calls = 0;
        let flaky = move || {
            calls += 1;
            if calls == 1 {
                Err("first call fails".to_string())
            } else {
                Ok(())
            }
        };
        let report = Job::new("import").step(flaky).run();
        assert_eq!(report.succeeded, 1, "the retry should have succeeded");
        assert_eq!(report.failed, 0);
    }

    #[test]
    fn a_step_that_never_succeeds_counts_as_failed() {
        let report = Job::new("import")
            .step(|| Ok(()))
            .step(|| Err("disk full".to_string()))
            .run();
        assert_eq!(
            report,
            Report {
                job: "import".to_string(),
                succeeded: 1,
                failed: 1,
            }
        );
    }

    #[test]
    fn on_done_can_send_the_report_through_a_oneshot_channel() {
        let (tx, mut rx) = oneshot::channel();
        let report = Job::new("export")
            .step(|| Ok(()))
            .on_done(move |report: &Report| {
                // `send` consumes the sender: this closure can run only once.
                let _ = tx.send(report.clone());
            })
            .run();
        assert_eq!(rx.try_recv(), Ok(report));
    }

    #[tokio::test]
    async fn a_job_can_run_inside_a_spawned_task() {
        let job = Job::new("cleanup").step(|| Ok(()));
        let report = tokio::spawn(async move { job.run() }).await.unwrap();
        assert_eq!(report.succeeded, 1);
    }
forbid:
  - pattern: '\b(?:Cell|RefCell|Mutex|RwLock)\b'
    message: "A bound that is too strong is not fixed by interior mutability. Ask the caller for less instead."
  - pattern: '\bunsafe\b'
    message: "Do not implement `Send` by hand: make the stored closures `Send`."
hints:
  - "For each callback, ask: how many times does the runner call it? `retry` and the steps: repeatedly, one call at a time. `on_done`: once."
  - "`FnMut` for repeated calls needs `mut op` and, in `run`, `&mut self.steps` (a `&mut Box<dyn FnMut…>` is itself `FnMut`)."
  - "A `Box<dyn FnOnce(&Report)>` can be called by value: take it out of the `Option` with `take()` (which needs `mut self`) and call it."
  - "`tokio::spawn` needs the job to be `Send`. A trait object is `Send` only if it says `+ Send`, in the type alias and in the method's bound."
time_limit_ms: 3000
```

```exercise
id: pass-the-function
title: "Make it idiomatic: callbacks that are called, not kept"
prompt: |
  These report helpers work and every test passes, but each takes its callback as a trait object
  (`&dyn Fn` or `Box<dyn Fn>`), although it only calls the callback inside the function and drops
  it. That costs an indirect call per order, stops inlining, and makes callers box or borrow
  closures for no reason. A reviewer asks for three changes:

  - take each callback as a generic `impl …` parameter by value, with the weakest of `Fn`,
    `FnMut` and `FnOnce` that fits how the function calls it;
  - where a closure only forwards its argument to a function or a method, pass the function or
    method path instead;
  - keep the tests compiling unchanged: they pass closures, method paths, a boxed closure and a
    reference to a closure, which a generic parameter accepts too.

  Done when the tests still pass, clippy is quiet with `redundant_closure_for_method_calls`
  added, and no `dyn Fn`, `&impl Fn` or `Box<impl …>` parameter is left.
languages: [rust]
starter:
  rust: |
    use std::collections::BTreeMap;

    #[derive(Debug, Clone, PartialEq)]
    pub struct Order {
        pub id: u64,
        pub customer: String,
        pub cents: u64,
        pub refunded: bool,
    }

    impl Order {
        pub fn is_refunded(&self) -> bool {
            self.refunded
        }

        pub fn customer_key(&self) -> String {
            self.customer.to_lowercase()
        }
    }

    /// How many orders match `keep`.
    pub fn count_where(orders: &[Order], keep: Box<dyn Fn(&Order) -> bool>) -> usize {
        orders.iter().filter(|o| keep(o)).count()
    }

    /// The sum of `amount` over every order.
    pub fn total_by(orders: &[Order], amount: &dyn Fn(&Order) -> u64) -> u64 {
        orders.iter().map(|o| amount(o)).sum()
    }

    /// Order totals grouped by `key`, in key order.
    pub fn group_totals(orders: &[Order], key: &dyn Fn(&Order) -> String) -> BTreeMap<String, u64> {
        let mut groups = BTreeMap::new();
        for order in orders {
            *groups.entry(key(order)).or_insert(0) += order.cents;
        }
        groups
    }

    /// The customers who have a refunded order, trimmed, without duplicates.
    pub fn refunded_customers(orders: &[Order]) -> Vec<String> {
        let mut names: Vec<String> = orders
            .iter()
            .filter(|o| o.is_refunded())
            .map(|o| o.customer.trim())
            .map(|s| s.to_string())
            .collect();
        names.sort();
        names.dedup();
        names
    }
test_file:
  rust: |
    use exercise::*;

    fn orders() -> Vec<Order> {
        let order = |id, customer: &str, cents, refunded| Order {
            id,
            customer: customer.to_string(),
            cents,
            refunded,
        };
        vec![
            order(1, "Ada", 1_200, false),
            order(2, " Grace ", 800, true),
            order(3, "ada", 300, false),
            order(4, "Grace", 4_000, true),
            order(5, "Linus", 50, false),
        ]
    }

    #[test]
    fn counts_orders_with_a_boxed_predicate() {
        let big = count_where(&orders(), Box::new(|o: &Order| o.cents >= 1_000));
        assert_eq!(big, 2, "orders 1 and 4 are at least 1,000 cents");
    }

    #[test]
    fn counts_orders_with_a_method_as_the_predicate() {
        let refunded = count_where(&orders(), Box::new(Order::is_refunded));
        assert_eq!(refunded, 2);
    }

    #[test]
    fn totals_any_amount() {
        let all = orders();
        assert_eq!(total_by(&all, &|o: &Order| o.cents), 6_350);
        let kept = total_by(&all, &|o: &Order| if o.refunded { 0 } else { o.cents });
        assert_eq!(kept, 1_550, "refunded orders contribute nothing");
    }

    #[test]
    fn groups_by_a_key_method() {
        let groups = group_totals(&orders(), &Order::customer_key);
        let got: Vec<(&str, u64)> = groups.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        assert_eq!(
            got,
            [
                (" grace ", 800),
                ("ada", 1_500),
                ("grace", 4_000),
                ("linus", 50)
            ]
        );
    }

    #[test]
    fn lists_refunded_customers_once_each() {
        assert_eq!(refunded_customers(&orders()), ["Grace"]);
    }
lints: [clippy::redundant_closure_for_method_calls]
forbid:
  - pattern: '\bdyn\s+Fn'
    message: "A callback that is called and dropped inside the function does not need a trait object: take `impl FnMut(...)` (or `Fn`, or `FnOnce`) by value."
  - pattern: '&\s*(?:mut\s+)?impl\s+Fn'
    message: "Take the callback by value: `impl FnMut(...)`. A caller who wants to keep their closure can still pass `&closure`."
  - pattern: 'Box\s*<\s*impl\b'
    message: "Take the callback itself, not a box of it."
hints:
  - "`orders.iter().filter(...)` calls the predicate once per order, one call at a time: what is the weakest bound for that?"
  - "`Box<dyn Fn(..)>` and `&F` (when `F: Fn`) both implement `FnMut` themselves, which is why the tests keep compiling."
  - "`.map(|o| amount(o))` is `.map(amount)` once `amount` is a generic `impl FnMut(&Order) -> u64`; `.map(|s| s.to_string())` on `&str` items is `.map(str::to_string)`."
time_limit_ms: 3000
```

## Senior signals

- You read a closure as a struct of its captures with a call method, and can say from its body which captures are references, which are moved, and which of `Fn`, `FnMut` and `FnOnce` it implements.
- You know `move` forces capture by value and has nothing to do with `FnOnce`; only moving a value out of the body does.
- You ask for the weakest bound a function needs (`FnOnce`, then `FnMut`, then `Fn`) and treat a `Cell` around a counter as a sign the bound is too strong.
- You take called-and-dropped callbacks generically and box stored ones, and you can quote the cost: an inlined call against an indirect one, a fraction of a nanosecond against under a nanosecond here, and one allocation per registration.
- You put `Send` and `'static` on stored callbacks deliberately, before the first release, because adding `Send` later breaks callers.
- You pass functions and method paths, use `try_for_each` and `collect::<Result<_, _>>()` where `?` would return from the closure, and know async closures and the `AsyncFn` traits since Rust 1.85.
- You know when a one-method trait beats a closure parameter, and offer both the way tower does with `Service` and `service_fn`.

## Check yourself

```quiz
- q: |-
    What does this program do?

    ```rust
    fn main() {
        let name = String::from("ada");
        let greet = move || println!("hello, {name}");
        greet();
        greet();
    }
    ```
  options: ["E0525: a `move` closure cannot be called through `&self`", "E0382: `move` makes the closure `FnOnce`, so the second call is a use after move", "It prints once, then panics because `name` was dropped", "It prints `hello, ada` twice"]
  answer: 3
  explanation: >-
    move forces the closure to capture name by value, so the closure owns the String. The body only reads it, so the closure implements Fn and can be called any number of times. A closure is FnOnce only when its body moves a captured value out (passing name by value to a function, returning it). The String is dropped once, when greet goes out of scope.
- q: |-
    What happens when you build this?

    ```rust fails
    fn call_twice(f: impl Fn()) {
        f();
        f();
    }

    fn main() {
        let mut log = Vec::new();
        call_twice(|| log.push("tick"));
        println!("{log:?}");
    }
    ```
  options: ["E0596: `log` cannot be borrowed as mutable inside a `Fn` closure", "It prints `[\"tick\", \"tick\"]`", "E0525: the closure only implements `FnOnce`", "E0373: the closure may outlive `log`, so it needs `move`"]
  answer: 0
  explanation: >-
    Pushing to log needs a unique borrow of it, so the closure is FnMut, and call_twice asks for Fn. Written inline, rustc reports E0596 and suggests changing the bound to FnMut, which is right: call_twice calls f twice, one call at a time. Nothing is moved out, so it is not FnOnce, and the closure does not outlive main, so move is not needed.
- q: |-
    A library stores callbacks like this. A user's service moves an `Alerts` into `tokio::spawn` and gets "future cannot be sent between threads safely". Which change does a reviewer ask the library for?

    ```rust
    pub struct Alerts {
        rules: Vec<Box<dyn Fn(u64) -> bool>>,
    }

    impl Alerts {
        pub fn add(&mut self, rule: impl Fn(u64) -> bool + 'static) {
            self.rules.push(Box::new(rule));
        }
    }
    ```
  options: ["Make `Alerts` generic over the rule type instead of boxing it", "Wrap `Alerts` in an `Arc<Mutex<_>>` inside the library", "Remove `'static`, so that rules may borrow from the caller", "Add `+ Send` to the boxed type and to the bound on `add`"]
  answer: 3
  explanation: >-
    A trait object is Send only if its type says so, because the compiler cannot see which closure is inside, so Vec<Box<dyn Fn(u64) -> bool>> makes Alerts non-Send. Adding + Send in both places fixes it and rejects non-Send rules at registration. A generic parameter would allow only one rule type per Alerts; removing 'static makes boxing borrowed closures impossible; a Mutex does not make its contents Send.
- q: >-
    A hot loop calls a small closure ten million times. Measured on this lesson's machine, how did a generic parameter (`F: Fn(u64) -> u64`) compare with `&dyn Fn(u64) -> u64` and a `fn(u64) -> u64` pointer?
  options: ["`&dyn Fn` was about ten times slower than the pointer", "About 0.2 ns against about 0.7 ns: the generic call was inlined", "All three cost the same, since a call is a call", "The `fn` pointer was fastest, as it needs no vtable"]
  answer: 1
  explanation: >-
    The generic version measured 0.18 ns per element because the closure was inlined into the loop and vectorised. The function pointer and the trait object both measured 0.72 ns: each is an indirect call the optimiser cannot see through, and the vtable lookup adds almost nothing on top. The difference matters in tight loops over millions of items, not for callbacks that run once per request.
- q: |-
    What happens when you build this?

    ```rust fails
    pub fn parse_all(raw: &str) -> Result<Vec<u16>, std::num::ParseIntError> {
        let mut out = Vec::new();
        raw.split(',').for_each(|p| out.push(p.trim().parse::<u16>()?));
        Ok(out)
    }
    ```
  options: ["It compiles: `?` returns the error from `parse_all`", "E0277: `?` is used in a closure that returns `()`", "It compiles, and bad numbers are silently skipped", "It compiles, but panics on the first bad number"]
  answer: 1
  explanation: >-
    A closure body is its own function, so ? inside it would return from the closure, and this closure returns (), which cannot carry an error. rustc reports E0277: the ? operator can only be used in a closure that returns Result or Option. Make the closure return a Result and use a consumer that stops at the first error, such as map(...).collect::<Result<Vec<_>, _>>() or try_for_each.
- q: >-
    A public function `fn on_finish(f: impl FnMut(Summary))` calls `f` exactly once. Callers want to move a `oneshot::Sender` into the closure and call `send` on it. What should the signature be?
  options: ["`Box<dyn FnMut(Summary)>`, so callers can store state in it", "Keep `FnMut`; callers can clone the sender inside the closure", "`impl Fn(Summary) + Send`, so the closure can run on any thread", "`impl FnOnce(Summary)`, the weakest bound that matches one call"]
  answer: 3
  explanation: >-
    oneshot::Sender::send consumes the sender, so the closure moves a capture out and implements only FnOnce. Because on_finish calls f once, FnOnce costs the function nothing and accepts every closure, including FnMut and Fn ones. A oneshot sender cannot be cloned, and a stronger bound (Fn, FnMut, a box) only rejects more callers.
```
