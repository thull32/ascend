---
slug: async-traits-and-lifetimes
title: "Async traits and lifetimes: Send bounds, 'static tasks, Pin and boxed futures"
description: Read the compiler errors async Rust is famous for and fix them on purpose, covering what an async fn captures, why spawned tasks need Send and 'static, async fn in traits and its Send gap, trait_variant, async-trait and boxed futures with their cost measured, Pin as a service engineer needs it, and the state of RTN and dyn async traits on Rust 1.98.
minutes: 50
difficulty: hard
tags: [rust, async, traits, lifetimes, pin, send, tokio, languages]
---
A Python service sends notifications through whichever channel a user prefers. The interface is a `Protocol`, and fire-and-forget is one call:

```python
class Notifier(Protocol):
    async def notify(self, user_id: int, message: str) -> None: ...


def notify_later(notifier: Notifier, user_id: int, message: str) -> None:
    asyncio.create_task(notifier.notify(user_id, message))
```

Since Rust 1.75, traits can have `async fn`, so the port looks almost the same, and the trait and its implementation compile:

```rust fails
pub trait Notifier {
    async fn notify(&self, user_id: u64, message: &str) -> Result<(), String>;
}

pub struct Email;

impl Notifier for Email {
    async fn notify(&self, user_id: u64, message: &str) -> Result<(), String> {
        println!("email to {user_id}: {message}");
        Ok(())
    }
}

/// Sends in the background so the request does not wait.
pub fn notify_later<N: Notifier + Send + Sync + 'static>(notifier: Arc<N>, user_id: u64, message: String) {
    tokio::spawn(async move {
        let _ = notifier.notify(user_id, &message).await;
    });
}
```

The generic function does not:

```text
error: future cannot be sent between threads safely
   --> examples/trait_spawn.rs:18:5
    |
 18 | /     tokio::spawn(async move {
 19 | |         let _ = notifier.notify(user_id, &message).await;
 20 | |     });
    | |______^ future created by async block is not `Send`
    |
    = help: within `{async block@examples/trait_spawn.rs:18:18: 18:28}`, the trait `Send` is not implemented for `impl Future<Output = Result<(), String>>`
note: future is not `Send` as it awaits another future which is not `Send`
   --> examples/trait_spawn.rs:19:17
    |
 19 |         let _ = notifier.notify(user_id, &message).await;
    |                 ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ await occurs here on type `impl Future<Output = Result<(), String>>`, which is not `Send`
note: required by a bound in `tokio::spawn`
help: `Send` can be made part of the associated future's guarantees for all implementations of `Notifier::notify`
    |
  4 -     async fn notify(&self, user_id: u64, message: &str) -> Result<(), String>;
  4 +     fn notify(&self, user_id: u64, message: &str) -> impl std::future::Future<Output = Result<(), String>> + Send;
    |
```

`N` is `Send`, `Sync` and `'static`; the arguments are owned. What is not `Send` is a type nobody wrote: the future that `N::notify` returns, which for a generic `N` the compiler knows nothing about. The same author, warming a cache in the background from a handler, meets the other half of the wall:

```rust fails
pub async fn on_request(cache: &PriceCache, sku: &str) {
    // Warm the cache in the background; do not make the request wait.
    tokio::spawn(cache.warm(sku));
}
```

```text
error[E0521]: borrowed data escapes outside of function
  --> examples/borrow_spawn.rs:17:5
   |
15 | pub async fn on_request(cache: &PriceCache, sku: &str) {
   |                         -----  - let's call the lifetime of this reference `'1`
   |                         |
   |                         `cache` is a reference that is only valid in the function body
16 |     // Warm the cache in the background; do not make the request wait.
17 |     tokio::spawn(cache.warm(sku));
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
   |     |
   |     `cache` escapes the function body here
   |     argument requires that `'1` must outlive `'static`
```

(A second, identical error follows for `sku`.) In Python both programs run. In Rust each error is the compiler asking a question the Python runtime never asks: can this future move to another thread, and will everything it points at still exist when it runs? This lesson answers those questions once, so that the errors become readable. It closes the module: [the async mental model](/learn/rust/concurrency-and-async/the-async-mental-model) explained what a future is, and this is what that model means for types and signatures.

## What an `async fn` returns

An `async fn` is sugar for a function that returns an anonymous future, and the future captures every argument, references included. These two signatures mean the same thing:

```rust
use std::future::Future;

pub struct PriceCache;

impl PriceCache {
    pub async fn warm(&self, sku: &str) {
        let _ = (self, sku);
    }

    // What the line above means: the future borrows `self` and `sku`
    // for as long as it exists.
    pub fn warm_desugared<'a>(&'a self, sku: &'a str) -> impl Future<Output = ()> + 'a {
        async move {
            let _ = (self, sku);
        }
    }
}
```

Nothing in the body runs at the call. `cache.warm(sku)` builds a struct holding `&PriceCache` and `&str`, and the body runs when that struct is polled. So the future cannot outlive either borrow: it is `+ 'a`. That one fact explains the `E0521` above. `tokio::spawn` requires `F: Future + Send + 'static`, because the task may run after `on_request` has returned (and on another worker thread); `cache.warm(sku)` is a future that lives only as long as two borrows that end when `on_request` returns.

Python has no such question because every value is reference-counted and kept alive by whoever points at it. Rust's equivalent of "kept alive by whoever points at it" is `Arc`, the second fix below.

## `Send + 'static`: the three fixes for each

When the compiler says a spawned future is not `'static`, it means the future borrows something. The three fixes, in the order to try them:

1. **Move owned data in.** Convert the borrowed arguments to owned values before spawning: `sku.to_owned()`, a cloned config struct, an `Arc`. An `async move` block then owns them.
2. **Clone an `Arc`.** For shared state, take `&Arc<T>` (or have `Arc<T>` in your `AppState`) and clone it into the task. This is what the cache needs:

```rust
pub async fn on_request(cache: &Arc<PriceCache>, sku: &str) {
    // The task owns what it uses: a clone of the Arc and its own String.
    let cache = Arc::clone(cache);
    let sku = sku.to_owned();
    tokio::spawn(async move { cache.warm(&sku).await });
}
```

   Inside the task, `cache.warm(&sku)` still borrows, but it borrows from values the task owns, so the borrow lives exactly as long as the task does.
3. **Do not spawn.** If the caller waits for the result anyway, the work does not need to be a separate task: `join!`, `select!` and a buffered stream run several futures inside the current task, and those futures may borrow freely, because the current task outlives them. A spawn whose handle is awaited on the next line is usually this case. ([Cancellation and structured concurrency](/learn/rust/concurrency-and-async/tasks-cancellation-and-structured-concurrency) covers when a `JoinSet` is the better owner.)

When it says a spawned future is not `Send`, it means some value alive across an `.await` is not `Send`. [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) traces the `MutexGuard` version and the [shared state lesson](/learn/rust/concurrency-and-async/shared-state-in-async) the axum `Handler` version. The three fixes are: end the value's scope before the `.await` (a block, or a synchronous helper); replace the type with its thread-safe twin (`Arc` for `Rc`, `std::sync::Mutex` for `RefCell`); or, when the code really is single-threaded, run it where `Send` is not required (`spawn_local` on a `LocalSet`). Read the error from the bottom up: "required by a bound in `tokio::spawn`" says who asked; "await occurs here" says where the future is suspended; "has type `X` which is not `Send`" names the value. The opening error has a fourth line those traces did not show, "it awaits another future which is not `Send`": the culprit is not a local variable but a future type whose `Send`-ness the compiler cannot see. That is the trait problem.

## `async fn` in traits, and the `Send` gap

`async fn` in traits is stable since Rust 1.75 (December 2023, announced in "Announcing `async fn` and return-position `impl Trait` in traits"). What works: a trait method declared `async fn`, implementations written as `async fn`, and generic code calling them with static dispatch and no allocation. Each implementation's future is its own anonymous type, chosen by the implementation.

That is the gap. A caller generic over `N: Notifier` knows the future's output type and nothing else: not its size, not whether it is `Send`. `N: Send` does not help, because the future is a different type from `N`. There is no stable syntax for a caller to say "and `N::notify`'s future is `Send`". The compiler warns trait authors about this before any caller hits it: with `async fn` in a `pub` trait, rustc's `async_fn_in_trait` lint fires on the declaration:

```text
warning: use of `async fn` in public traits is discouraged as auto trait bounds cannot be specified
 --> lint.rs:2:5
  |
2 |     async fn notify(&self, user_id: u64, message: &str) -> Result<(), String>;
  |     ^^^^^
  |
  = note: you can suppress this lint if you plan to use the trait only in your own code, or do not care about auto traits like `Send` on the `Future`
  = note: `#[warn(async_fn_in_trait)]` on by default
```

On stable Rust 1.98 there are three answers, and the ecosystem uses all three.

**1. Write the bound into the trait.** Declare the method as a plain `fn` returning `impl Future<Output = T> + Send`. Implementations may still be written as `async fn`:

```rust
pub trait Notifier: Send + Sync {
    fn notify(&self, user_id: u64, message: &str) -> impl Future<Output = Result<(), String>> + Send;
}

pub struct Email;

impl Notifier for Email {
    // An implementation may still be written as `async fn`.
    async fn notify(&self, user_id: u64, message: &str) -> Result<(), String> {
        tokio::task::yield_now().await;
        println!("email to {user_id}: {message}");
        Ok(())
    }
}
```

Now `notify_later` compiles, and an implementation that is not `Send` is rejected *at the implementation*, where the fix is, instead of at some caller's spawn:

```rust fails
impl Notifier for Sms {
    async fn notify(&self, user_id: u64, message: &str) -> Result<(), String> {
        let template = Rc::new(format!("SMS for {user_id}: {{}}"));
        tokio::task::yield_now().await;
        println!("{}", template.replace("{}", message));
        Ok(())
    }
}
```

```text
error: future cannot be sent between threads safely
  --> examples/send_trait.rs:23:60
   |
23 |     async fn notify(&self, user_id: u64, message: &str) -> Result<(), String> {
   |                                                            ^^^^^^^^^^^^^^^^^^ future returned by `notify` is not `Send`
   |
   = help: within `impl Future<Output = Result<(), String>>`, the trait `Send` is not implemented for `Rc<String>`
note: future is not `Send` as this value is used across an await
  --> examples/send_trait.rs:25:34
   |
24 |         let template = Rc::new(format!("SMS for {user_id}: {{}}"));
   |             -------- has type `Rc<String>` which is not `Send`
25 |         tokio::task::yield_now().await;
   |                                  ^^^^^ await occurs here, with `template` maybe used later
note: required by a bound in `Notifier::notify::{anon_assoc#0}`
```

The cost is that the trait now excludes single-threaded implementations, and removing the bound later is a breaking change. For a service's own traits (a repository, a client, a notifier), that is the right trade: everything runs on the multi-threaded runtime anyway.

**2. `trait_variant`.** For a library that wants both, the 1.75 announcement recommends the `trait-variant` crate (rust-lang's `impl-trait-utils`). `#[trait_variant::make(Notifier: Send)]` on a `LocalNotifier` trait generates a second trait whose futures carry `+ Send`:

```rust
/// Generates `Notifier`, the same trait with `+ Send` on every returned future.
#[trait_variant::make(Notifier: Send)]
pub trait LocalNotifier {
    async fn notify(&self, user_id: u64, message: &str) -> Result<(), String>;
}
```

Implementors pick the variant they can satisfy; generic code that spawns bounds on `Notifier`.

**3. `async-trait`.** Before 1.75 this crate was the only way, and it is still common. `#[async_trait]` rewrites each `async fn` into a method returning `Pin<Box<dyn Future<Output = T> + Send + 'async_trait>>` (or without `Send` under `#[async_trait(?Send)]`). Every call allocates. In exchange, the trait is dyn-compatible, which no native async trait is on 1.98:

```rust fails
fn main() {
    let _b: Box<dyn Service> = Box::new(S);
}
```

```text
error[E0038]: the trait `Service` is not dyn compatible
 --> examples/dynasync.rs:9:21
  |
9 |     let _b: Box<dyn Service> = Box::new(S);
  |                     ^^^^^^^ `Service` is not dyn compatible
  |
note: for a trait to be dyn compatible it needs to allow building a vtable
...
2 |     async fn call(&self, req: u32) -> u32;
  |              ^^^^ ...because method `call` is `async`
```

### Return-type notation and `dyn` async traits on 1.98

The direct fix for the `Send` gap is return-type notation (RTN, RFC 3654): a bound on the method's return type, written at the call site. On rustc 1.98.1 it is still unstable:

```rust fails
fn spawn_it<T: Service + Send + Sync + 'static>(svc: T)
where
    T::call(..): Send,
{
```

```text
error[E0658]: return type notation is experimental
 --> examples/rtn.rs:7:12
  |
7 |     T::call(..): Send,
  |            ^^^^
```

The Rust project's 2026 goal "Prepare TAIT + RTN for stabilization" says RTN is fully implemented on nightly behind `return_type_notation`, and that stabilization is blocked on the next-generation trait solver. Native `dyn` support for async methods is a separate 2026 goal, "Native async fn dynamic dispatch in traits", whose stated aim for the year is to settle on a design, not to stabilise one. Until either ships, the three answers above are the whole toolkit; write code that does not depend on a release date.

## Boxing futures: when you need it, and what it costs

A boxed future is `Pin<Box<dyn Future<Output = T> + Send + 'a>>`, which the `futures` crate names `BoxFuture<'a, T>`. It erases the future's type, so it has one known size and can be stored, returned from a dyn-compatible method, or put in a collection. You need it in three places.

**Recursion.** An `async fn` that awaits itself would contain its own future, which has no finite size:

```rust fails
/// Counts a category and everything under it.
async fn count(category: &Category) -> usize {
    let mut total = 1;
    for child in &category.children {
        total += count(child).await;
    }
    total
}
```

```text
error[E0733]: recursion in an async fn requires boxing
  --> examples/recurse.rs:7:1
   |
 7 | async fn count(category: &Category) -> usize {
   | ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
...
10 |         total += count(child).await;
   |                  ------------------ recursive call here
   |
   = note: a recursive `async fn` call must introduce indirection such as `Box::pin` to avoid an infinitely sized future
```

Since Rust 1.77 the fix is one call at the recursion site, with no change to the signature:

```rust
        total += Box::pin(count(child)).await;
```

On a three-level tree of five categories it prints `5 categories`. Before 1.77 you had to rewrite the function to return a `BoxFuture`, which is why older code (and the `async-recursion` crate) does that. Recursion through a heap collection already has the indirection: the futures that `futures::future::try_join_all` collects live in a `Vec`, so mapping a recursive call through it compiles without `Box::pin`.

**Heterogeneous futures and `dyn` traits.** A list of notifiers chosen from configuration at run time needs one type for all of them. Either write the boxing by hand, which keeps the trait dyn-compatible without a macro, or let `#[async_trait]` write it:

```rust
/// Dyn-compatible: the method returns a boxed future instead of an anonymous one.
pub trait Notifier: Send + Sync {
    fn notify<'a>(&'a self, user_id: u64, message: &'a str) -> BoxFuture<'a, Result<(), String>>;
}

pub struct Email;

impl Notifier for Email {
    fn notify<'a>(&'a self, user_id: u64, message: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            tokio::task::yield_now().await;
            println!("email to {user_id}: {message}");
            Ok(())
        })
    }
}
```

The `'a` ties the boxed future to both borrows, exactly as the desugared `async fn` did.

**Large futures.** A future is as big as everything it holds across its awaits, nested futures included, and it is built on the stack before `tokio::spawn` moves it to the heap. An `async fn` that keeps a 20,000-byte buffer across an await made its caller's future 20,032 bytes here. Clippy's `large_futures` (pedantic) flags awaits on futures over 16 KiB and suggests `Box::pin` at the call.

What boxing costs, measured with rustc 1.98.1 `--release`, async-trait 0.1.92 and Tokio 1.54.2 on the course's Ryzen 9 9950X3D under WSL2, 10 million calls of a trivial async method on a current-thread runtime, three runs within 5%:

| Call | Time per call |
|---|---|
| Native `async fn` in a trait, through a generic (static dispatch) | 0.65 ns |
| `#[async_trait]` method, through a generic | 7.3 ns |
| `#[async_trait]` method, through `&dyn Trait` | 8.6 ns |
| `Box::pin` of a ready future and `.await`, nothing else | 7.0 ns |

The native call inlined to almost nothing. The boxed versions cost one allocation and one deallocation per call (about 7 ns, the last row), plus an indirect call through the vtable for `dyn` (about 1 ns more). Next to a 1 ms database query this is 0.001%; it matters only for an async method called millions of times per second in a hot loop, such as a per-byte decoder or per-item middleware. So box where it buys something (dynamic dispatch, recursion, a smaller future) and not by reflex.

## `Pin` in practice

[Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) gives the reason `poll` takes `Pin<&mut Self>`: a future may borrow from its own fields across an await, so once it has been polled it must not move. Most of the time you never see it, because `.await` pins for you. You meet it when you poll a future *by reference* so that it survives a loop, typically a deadline in a `select!`:

```rust
/// Collects messages for at most 50 ms in total, however many arrive.
async fn collect_batch(rx: &mut mpsc::Receiver<u32>) -> Vec<u32> {
    let mut batch = Vec::new();
    let mut deadline = std::pin::pin!(sleep(Duration::from_millis(50)));
    loop {
        tokio::select! {
            Some(n) = rx.recv() => batch.push(n),
            () = &mut deadline => break,
        }
    }
    batch
}
```

Write the deadline line the obvious way, `let deadline = sleep(Duration::from_millis(50));`, and rustc 1.98 refuses (the first of two identical errors):

```text
error[E0277]: `PhantomPinned` cannot be unpinned
  --> examples/pin_loop.rs:11:9
   |
11 | /         tokio::select! {
12 | |             Some(n) = rx.recv() => batch.push(n),
13 | |             () = &mut deadline => break,
14 | |         }
   | |         ^
   | |         |
   | |_________within `(PhantomData<&()>, PhantomPinned)`, the trait `Unpin` is not implemented for `PhantomPinned`
   |           required by a bound introduced by this call
   |
   = note: consider using the `pin!` macro
           consider using `Box::pin` if you need to access the pinned value outside of the current scope
   = note: required because it appears within the type `(PhantomData<&()>, PhantomPinned)`
   = note: required for `Sleep` to implement `Unpin`
   = note: required for `&mut Sleep` to implement `Future`
```

Read the `note`s from the bottom: `&mut F` is a future only when `F: Unpin`, and Tokio's `Sleep` is not `Unpin` (it is linked into the timer wheel by address). The fix the note suggests is the one line in the version above: with `std::pin::pin!`, `deadline` is a `Pin<&mut Sleep>`, and `&mut` of that is `Unpin` and a future. With messages arriving every 20 ms the loop collects `[0, 1, 2]` and stops at 50 ms. (Creating the sleep inside the loop instead would restart the 50 ms on every message, the classic bug this shape avoids.)

What a service engineer needs, and no more:

- **`std::pin::pin!(fut)`** (stable since Rust 1.68) and **`tokio::pin!(fut)`** pin on the stack, for polling by reference in a loop or `select!`. Prefer the standard one in new code; `tokio::pin!` and `futures::pin_mut!` are older spellings of the same idea.
- **`Box::pin(fut)`** pins on the heap, when the pinned future must be returned, stored in a struct or put in a collection. `Pin<Box<F>>` is itself `Unpin`.
- **Most of your types are `Unpin`.** It is an auto trait: structs of `String`s, `Vec`s, `Arc`s and integers are `Unpin`, so pinning them is a no-op. Futures from `async` blocks and some library futures (`Sleep`, streams built with `async-stream`) are the exceptions.
- **You almost never write a pin projection by hand.** Implementing `Future` or `Stream` on your own struct that wraps another future needs pinned access to a field, and doing that soundly by hand needs `unsafe`. The ecosystem uses `pin-project-lite` (Tokio and tower do); in service code, an `async fn` or `async` block is almost always the better way to write the same future.

## Lifetimes in async signatures

Elision works in `async fn` exactly as in ordinary functions, with one consequence that matters: the returned future captures *all* input lifetimes. `async fn get(&self, key: &str) -> Option<String>` borrows both `self` and `key` until the future completes, even though the output borrows neither. If a caller needs the future to outlive `key`, the signature must take `String`.

Two `'static`s show up often. A trait object without a lifetime is `'static` by default: `Box<dyn Notifier>` means `Box<dyn Notifier + 'static>`, so an implementation holding a `&Config` cannot go in it; `Arc<Config>` can. And `tokio::spawn`'s `'static` is about the future, not about how long it runs: a future that owns everything it touches is `'static` even if it finishes in a microsecond.

Then there are the higher-ranked errors, which read as if the compiler had stopped making sense:

```rust fails
async fn lookup(id: &u64) -> u64 {
    *id
}

async fn total(ids: Vec<u64>) -> u64 {
    stream::iter(&ids)
        .map(|id| lookup(id))
        .buffer_unordered(4)
        .fold(0, |acc, x| async move { acc + x })
        .await
}

#[tokio::main]
async fn main() {
    println!("{}", tokio::spawn(total(vec![1, 2, 3])).await.unwrap());
}
```

```text
error: implementation of `FnOnce` is not general enough
  --> examples/general.rs:17:20
   |
17 |     println!("{}", tokio::spawn(total(vec![1, 2, 3])).await.unwrap());
   |                    ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ implementation of `FnOnce` is not general enough
   |
   = note: closure with signature `fn(&'0 u64) -> impl futures::Future<Output = u64>` must implement `FnOnce<(&'1 u64,)>`, for any two lifetimes `'0` and `'1`...
   = note: ...but it actually implements `FnOnce<(&u64,)>`
```

`total(...).await` on its own compiles; only the spawn fails. To prove the spawned future `Send`, the compiler must reason about the closure and the futures it creates "for any lifetime" of the borrowed items, and it cannot carry the specific lifetime of `&ids` through the stream adapters. Its sibling, "implementation of `Send` is not general enough", has the same cause. What these errors usually mean in practice: *a spawned future holds a stream or closure over borrowed items*. The standard workarounds, in order: make the items owned, which compiles and prints 6:

```rust
async fn total(ids: Vec<u64>) -> u64 {
    stream::iter(ids)
        .map(|id| async move { lookup(&id).await })
        .buffer_unordered(4)
        .fold(0, |acc, x| async move { acc + x })
        .await
}
```

Or move the borrowing part into a separate `async fn` that takes owned data; or, as a last resort, box the stream or future to erase its type. They are compiler limitations, tracked as open issues, not bugs in your code; owning the data is the change a reviewer would ask for anyway.

## Async closures

Rust 1.85 (February 2025) stabilised `async || { … }` closures and the `AsyncFn`, `AsyncFnMut` and `AsyncFnOnce` traits. They fix a real gap: a closure returning an `async` block cannot lend its captures to that block. A retry helper written the old way fails as soon as the closure mutates something it captured:

```rust fails
async fn retry<T, F, Fut>(mut op: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    for _ in 0..2 {
        if let Ok(v) = op().await {
            return Ok(v);
        }
    }
    op().await
}
```

```text
error: captured variable cannot escape `FnMut` closure body
  --> examples/closure_old.rs:19:27
   |
18 |       let mut log = Vec::new();
   |           ------- variable defined here
19 |       let result = retry(|| async {
   |  _________________________-_^
   | |                         |
   | |                         inferred to be a `FnMut` closure
20 | |         log.push("attempt");
   | |         --- variable captured here
21 | |         if log.len() < 3 { Err("busy".to_string()) } else { Ok(log.len()) }
22 | |     })
   | |_____^ returns an `async` block that contains a reference to a captured variable, which then escapes the closure body
```

With an `AsyncFnMut` parameter and `async ||` at the call site, the same logic compiles:

```rust
async fn retry<T>(mut op: impl AsyncFnMut() -> Result<T, String>) -> Result<T, String> {
    for _ in 0..2 {
        if let Ok(v) = op().await {
            return Ok(v);
        }
    }
    op().await
}

#[tokio::main]
async fn main() {
    let mut log = Vec::new();
    let result = retry(async || {
        log.push("attempt");
        if log.len() < 3 { Err("busy".to_string()) } else { Ok(log.len()) }
    })
    .await;
    println!("{result:?} after {log:?}");
}
```

```text
Ok(3) after ["attempt", "attempt", "attempt"]
```

This works because calling an `AsyncFnMut` returns a future that may borrow from the closure itself for the length of the call, which no `FnMut() -> Fut` signature can express. Prefer `AsyncFn*` bounds for any new API that takes an async callback; the `F: Fn() -> Fut` pattern remains where a library predates 1.85.

## Streams and async iteration, honestly

There is no async iterator in stable Rust. `std::async_iter::AsyncIterator` exists but is unstable on 1.98 (`E0658`, feature `async_iterator`), `async gen` blocks are experimental, and there is no `for await` loop. What the ecosystem uses is the `Stream` trait from `futures` (and Tokio's re-exports in `tokio-stream`), consumed with `while let Some(item) = stream.next().await`, combined with `StreamExt` adapters, and produced either by adapters over channels (`ReceiverStream`, as this repository's SSE route does), by `futures::stream::unfold`, or by the `async-stream` macros. It works, but a hand-written `Stream` needs `poll_next` and pinning, and stream-returning functions often end in `impl Stream<Item = T> + Send + 'a` or `BoxStream<'a, T>`, the same choices as for futures.

## Choosing a shape

| Situation | Write | Cost | Notes |
|---|---|---|---|
| Your own trait, used generically, on a multi-threaded runtime | `fn m(&self) -> impl Future<Output = T> + Send` in the trait, `async fn` in impls | None | The usual choice for services; non-`Send` impls fail at the impl |
| A library trait whose users may be single-threaded | `#[trait_variant::make(SendTrait: Send)]` on the local trait | None | Two traits, implementors pick one |
| Private trait, never spawned | `async fn` in the trait | None | `async_fn_in_trait` fires only on public traits |
| Implementations chosen at run time (`Vec<Box<dyn T>>`, plugins) | `BoxFuture<'a, T>` by hand, or `#[async_trait]` | ~7–9 ns and an allocation per call | Until native `dyn` async ships |
| Recursion | `Box::pin(f(..)).await` at the call (1.77+) | One allocation per level | Or recurse through a collection |
| A future too large to keep inline | `Box::pin` at the call | One allocation | `clippy::large_futures` finds them |
| A callback that is async | `impl AsyncFn(..) -> T` (1.85+) | None | Replaces `F: Fn() -> Fut` |

## What the community settled on, and where it still argues

Settled: the 1.75 announcement's guidance (write the `Send` bound into public traits or use `trait_variant`); rustc's `async_fn_in_trait` lint enforcing it; `Box::pin` for recursion; `pin!` for polling by reference; `pin-project-lite` for projections in libraries. Tokio and tower define their core abstractions without `async fn` in traits: tower's `Service` has an associated `Future` type, so every middleware names its future (or boxes it) explicitly, which is why tower code is full of `Pin<Box<dyn Future …>>`.

Still argued:

- **`async-trait` in new code.** Many codebases still use it everywhere because it handles `Send`, `dyn` and lifetimes in one attribute, and the allocation is invisible next to I/O. The other view is that it hides an allocation per call and a type erasure that native traits do not need. This course: native traits with the bound written out for anything generic; `async-trait` or a hand-written `BoxFuture` only where you need `dyn`, and nothing in a hot loop.
- **Committing to `Send`.** Writing `+ Send` into a trait excludes thread-per-core runtimes (Glommio, monoio, Tokio's `LocalSet`). Library authors who serve both use `trait_variant`; service authors on Tokio's default runtime commit to `Send` and move on.
- **Waiting for RTN.** Some library authors keep `async fn` (and the lint allowed) in public traits, betting that RTN will let callers add `Send` later. It may; on 1.98 their users cannot spawn generic code without workarounds. This course: do not ship an API whose main use needs an unstable feature.

## When to break the rule

- **Boxing in a hot loop** is fine when the loop is dominated by I/O, which is nearly always. Measure before replacing `#[async_trait]` in an existing codebase for speed.
- **Non-`Send` futures on purpose**: a `LocalSet` with `Rc` state, a thread-per-core server, WebAssembly in a browser. Then `async fn` in a private trait is exactly right, and `#[async_trait(?Send)]` exists for `dyn`.
- **`'static` by cloning large data** is wasteful when the caller waits for the result: use `join!` or a buffered stream in the same task and borrow instead.
- **A hand-written `Future` impl** is justified for a reusable primitive (a rate limiter, a timeout wrapper) in a library, with `pin-project-lite`; in a service, write an `async fn`.

## How it fails in production

**Symptom: a library release with a new trait method breaks every downstream service with "future cannot be sent between threads safely" at their `tokio::spawn` sites.** Diagnosis: the trait was published with `async fn` (lint allowed), and downstream generic code needed `Send`. Adding the bound now is itself a breaking change for any non-`Send` implementor. Fix: decide `Send` at design time; use `trait_variant` if both kinds of user exist; treat `#[allow(async_fn_in_trait)]` on a public trait as a review blocker.

**Symptom: a debug build overflows its stack when a request starts, or memory per connection is several times what you expected.** Diagnosis: a deeply nested chain of `async fn`s holding large buffers across awaits produced a future of tens or hundreds of kilobytes, built on the stack before being spawned and then held per task. Fix: `clippy::large_futures` in CI, `Box::pin` the large inner future, and keep big buffers out of state that spans an await.

**Symptom: the CPU profile of a high-throughput proxy shows a large share of samples in the allocator, under `async_trait` frames.** Diagnosis: a per-request middleware chain where every layer is an `#[async_trait]` method, so each request allocates and frees several boxed futures. Fix: static dispatch for the hot layers (native traits with `impl Future + Send`, generics), boxing only at the one point where the type must be erased.

## What a reviewer flags

- **`async fn` in a `pub` trait with `async_fn_in_trait` allowed.** Write the `Send` bound in, or use `trait_variant`.
- **`#[async_trait]` on a trait that is never used as `dyn`.** Native async traits do the same without the allocation.
- **Cloning large data to satisfy `'static` when the caller awaits the result anyway.** Do not spawn; run it in the current task.
- **`&T` parameters on functions whose futures are stored or spawned.** Take `Arc<T>` or owned values.
- **A `select!` loop that creates its deadline inside the loop.** Create it once, `pin!` it, poll `&mut deadline`.
- **Hand-written pin projections or `unsafe` in `poll`.** `pin-project-lite`, or an `async fn`.
- **`F: Fn() -> Fut` callbacks in new code.** `AsyncFn` bounds.

## Where this leads

This module started with `Send` and `Sync` between threads ([fearless concurrency](/learn/rust/concurrency-and-async/fearless-concurrency-for-real)), built the model of a future polled by an executor ([the async mental model](/learn/rust/concurrency-and-async/the-async-mental-model)), and then followed the consequences: tasks owned and cancelled by drop ([cancellation and structured concurrency](/learn/rust/concurrency-and-async/tasks-cancellation-and-structured-concurrency)), state shared by short locks or owned by actors ([shared state](/learn/rust/concurrency-and-async/shared-state-in-async)), and limits on everything that can grow ([backpressure and blocking](/learn/rust/concurrency-and-async/backpressure-and-blocking)). This lesson is the type-level summary of all of it: `Send` because tasks move between workers, `'static` because they outlive their spawner, `Pin` because futures borrow from themselves, boxes where a type must be erased.

The services module builds on exactly these pieces. tower's `Service` trait is a dyn-compatible async trait written by hand: `fn call(&mut self, req) -> Self::Future` with an associated future type, so every middleware either names its future or boxes it. axum handlers are `async fn`s whose futures must be `Send` and whose state must be `Clone + Send + Sync + 'static`, which is why the `Handler` error in the shared state lesson looked the way it did.

## Exercises

```exercise
id: box-the-recursion
title: "Fix it: a recursive category loader that does not compile"
prompt: |
  `load_tree` loads a category and, recursively, every category below it, one row at a time. It does
  not compile: an `async fn` that awaits itself would contain its own future.

  Make it compile, and make it safe against bad data at the same time: categories nest at most
  `MAX_DEPTH` levels (the root is depth 0), so a category that would sit at depth `MAX_DEPTH` is a
  cycle in the data and must be refused with `LoadError::TooDeep(id)` instead of being followed for
  ever. Keep the public signature of `load_tree`; the result must still be spawnable.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;
    use std::time::Duration;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Node {
        pub id: u32,
        pub name: String,
        pub children: Vec<Node>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum LoadError {
        Missing(u32),
        /// The category sits deeper than `MAX_DEPTH`: the data has a cycle.
        TooDeep(u32),
    }

    /// The root is at depth 0; no category may sit at depth `MAX_DEPTH` or below.
    pub const MAX_DEPTH: usize = 8;

    /// Stands in for the categories table: every row lookup takes 10 ms.
    pub struct Catalog {
        rows: HashMap<u32, (String, Vec<u32>)>,
    }

    impl Catalog {
        pub fn new(rows: &[(u32, &str, &[u32])]) -> Self {
            let rows = rows
                .iter()
                .map(|(id, name, children)| (*id, (name.to_string(), children.to_vec())))
                .collect();
            Catalog { rows }
        }

        /// The category's name and the ids of its direct children.
        pub async fn row(&self, id: u32) -> Result<(String, Vec<u32>), LoadError> {
            tokio::time::sleep(Duration::from_millis(10)).await;
            self.rows.get(&id).cloned().ok_or(LoadError::Missing(id))
        }
    }

    /// Loads a category and everything below it, one row at a time.
    pub async fn load_tree(catalog: &Catalog, id: u32) -> Result<Node, LoadError> {
        let (name, child_ids) = catalog.row(id).await?;
        let mut children = Vec::new();
        for child in child_ids {
            children.push(load_tree(catalog, child).await?);
        }
        Ok(Node { id, name, children })
    }
test_file:
  rust: |
    use std::sync::Arc;

    use exercise::*;
    use tokio::time::{Duration, timeout};

    fn catalog() -> Catalog {
        Catalog::new(&[
            (1, "all", &[2, 3]),
            (2, "books", &[4, 5]),
            (3, "music", &[]),
            (4, "fiction", &[]),
            (5, "history", &[]),
        ])
    }

    fn leaf(id: u32, name: &str) -> Node {
        Node {
            id,
            name: name.to_string(),
            children: Vec::new(),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_leaf_loads_on_its_own() {
        assert_eq!(load_tree(&catalog(), 3).await, Ok(leaf(3, "music")));
    }

    #[tokio::test(start_paused = true)]
    async fn the_whole_tree_is_loaded() {
        let books = Node {
            id: 2,
            name: "books".into(),
            children: vec![leaf(4, "fiction"), leaf(5, "history")],
        };
        let expected = Node {
            id: 1,
            name: "all".into(),
            children: vec![books, leaf(3, "music")],
        };
        assert_eq!(load_tree(&catalog(), 1).await, Ok(expected));
    }

    #[tokio::test(start_paused = true)]
    async fn a_cycle_is_reported_instead_of_followed_forever() {
        let cyclic = Catalog::new(&[(1, "a", &[2]), (2, "b", &[1])]);
        let result = timeout(Duration::from_secs(1), load_tree(&cyclic, 1))
            .await
            .expect("a cycle in the data should be refused, not followed for ever");
        assert_eq!(
            result,
            Err(LoadError::TooDeep(1)),
            "depths 0 to 7 load; the category reached at depth 8 is refused"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_chain_of_max_depth_levels_is_fine() {
        let ids: Vec<u32> = (1..=MAX_DEPTH as u32).collect();
        let children: Vec<Vec<u32>> = ids
            .iter()
            .map(|&id| {
                if id < MAX_DEPTH as u32 {
                    vec![id + 1]
                } else {
                    vec![]
                }
            })
            .collect();
        let rows: Vec<(u32, &str, &[u32])> = ids
            .iter()
            .zip(&children)
            .map(|(&id, c)| (id, "level", c.as_slice()))
            .collect();
        let mut node = load_tree(&Catalog::new(&rows), 1).await.unwrap();
        let mut depth = 1;
        while let Some(child) = node.children.pop() {
            node = child;
            depth += 1;
        }
        assert_eq!(
            depth, MAX_DEPTH,
            "{MAX_DEPTH} nested levels should all load"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_missing_child_is_an_error() {
        let broken = Catalog::new(&[(1, "all", &[2, 9]), (2, "books", &[])]);
        assert_eq!(load_tree(&broken, 1).await, Err(LoadError::Missing(9)));
    }

    #[tokio::test(start_paused = true)]
    async fn the_load_can_run_in_a_spawned_task() {
        let catalog = Arc::new(catalog());
        let task = tokio::spawn(async move { load_tree(&catalog, 2).await });
        let books = task.await.unwrap().unwrap();
        assert_eq!(books.children.len(), 2);
    }
hints:
  - "Read the compiler's note: the recursive call needs indirection. Since Rust 1.77, `Box::pin(call).await` at the call site is enough."
  - "The depth has to travel with the recursion, but `load_tree`'s signature must not change: keep it as a thin wrapper around a private `async fn` that takes the depth."
  - "Check the depth before loading the row, and return `Err(LoadError::TooDeep(id))` for the id you were asked to load."
time_limit_ms: 3000
```

```exercise
id: send-bound-not-boxes
title: "Make it idiomatic: a store trait without a box per call"
prompt: |
  `Store` was written the way async traits were written before Rust 1.75: every method returns a
  boxed `dyn Future`, and every implementation wraps its body in `Box::pin(async move { ... })`. It
  works, and every test passes. But the trait is only ever used generically (`copy_in_background` is
  generic over `S: Store`), never as `dyn Store`, so each call pays an allocation for type erasure
  nobody needs.

  Rewrite it with native async traits: implementations written as plain `async fn`, no boxed futures
  and no `Pin` anywhere. `copy_in_background` must still be able to spawn the futures, so the trait
  has to promise that they are `Send`.

  Keep `MemoryStore`, `Remote` and `copy_in_background` working as they are. Done when the tests still
  pass, the compiler and clippy are quiet, and no `Box::pin`, `BoxFuture` or `Pin` is left.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::task::JoinHandle;

    pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

    /// A key-value store. Only ever used generically, never as `dyn Store`.
    pub trait Store: Send + Sync {
        fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Option<String>>;
        fn put<'a>(&'a self, key: &'a str, value: String) -> BoxFuture<'a, ()>;
    }

    #[derive(Default)]
    pub struct MemoryStore {
        map: Mutex<HashMap<String, String>>,
    }

    impl Store for MemoryStore {
        fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Option<String>> {
            Box::pin(async move { self.map.lock().unwrap().get(key).cloned() })
        }

        fn put<'a>(&'a self, key: &'a str, value: String) -> BoxFuture<'a, ()> {
            Box::pin(async move {
                self.map.lock().unwrap().insert(key.to_string(), value);
            })
        }
    }

    /// Wraps another store and adds network latency to every call.
    pub struct Remote<S> {
        pub inner: S,
        pub latency: Duration,
    }

    impl<S: Store> Store for Remote<S> {
        fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Option<String>> {
            Box::pin(async move {
                tokio::time::sleep(self.latency).await;
                self.inner.get(key).await
            })
        }

        fn put<'a>(&'a self, key: &'a str, value: String) -> BoxFuture<'a, ()> {
            Box::pin(async move {
                tokio::time::sleep(self.latency).await;
                self.inner.put(key, value).await;
            })
        }
    }

    /// Copies `from` to `to` in a background task; the task returns whether `from` existed.
    pub fn copy_in_background<S: Store + 'static>(
        store: Arc<S>,
        from: String,
        to: String,
    ) -> JoinHandle<bool> {
        tokio::spawn(async move {
            match store.get(&from).await {
                Some(value) => {
                    store.put(&to, value).await;
                    true
                }
                None => false,
            }
        })
    }
test_file:
  rust: |
    use std::sync::Arc;

    use exercise::*;
    use tokio::time::{Duration, Instant};

    #[tokio::test(start_paused = true)]
    async fn a_value_that_was_put_can_be_got() {
        let store = MemoryStore::default();
        store.put("greeting", "hello".to_string()).await;
        assert_eq!(store.get("greeting").await.as_deref(), Some("hello"));
        assert_eq!(store.get("missing").await, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_remote_store_adds_its_latency_to_each_call() {
        let store = Remote {
            inner: MemoryStore::default(),
            latency: Duration::from_millis(20),
        };
        let start = Instant::now();
        store.put("k", "v".to_string()).await;
        assert_eq!(store.get("k").await.as_deref(), Some("v"));
        assert_eq!(start.elapsed(), Duration::from_millis(40));
    }

    #[tokio::test(start_paused = true)]
    async fn copies_run_in_spawned_tasks_for_any_store() {
        let local = Arc::new(MemoryStore::default());
        local.put("a", "1".to_string()).await;
        assert!(
            copy_in_background(Arc::clone(&local), "a".into(), "b".into())
                .await
                .unwrap()
        );
        assert_eq!(local.get("b").await.as_deref(), Some("1"));

        let remote = Arc::new(Remote {
            inner: MemoryStore::default(),
            latency: Duration::from_millis(5),
        });
        assert!(
            !copy_in_background(remote, "nothing".into(), "x".into())
                .await
                .unwrap()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn stores_nest() {
        let store = Remote {
            inner: Remote {
                inner: MemoryStore::default(),
                latency: Duration::from_millis(5),
            },
            latency: Duration::from_millis(10),
        };
        let start = Instant::now();
        store.put("k", "v".to_string()).await;
        assert_eq!(start.elapsed(), Duration::from_millis(15));
    }
forbid:
  - pattern: 'Box::pin|\bBoxFuture\b|\bPin\b'
    message: "The trait is only used generically: return `impl Future<Output = T> + Send` from the trait methods and write the implementations as `async fn`, with no box."
hints:
  - "Writing `async fn get(&self, key: &str) -> Option<String>;` in the trait compiles on its own, but then `copy_in_background` cannot spawn: nothing says the future is `Send`. Read the compiler's `help:` line."
  - "Declare each trait method as `fn get(&self, key: &str) -> impl Future<Output = Option<String>> + Send;`. Implementations may still be written as `async fn`."
  - "Once the futures are no longer boxed, the explicit `'a` lifetimes are not needed either: elision ties the future to `&self` and `key` for you."
time_limit_ms: 3000
```

## Senior signals

- You can desugar an `async fn` signature and say which borrows its future holds, and why that makes it non-`'static`.
- You fix "not `'static`" by moving owned data or an `Arc` into the task, or by not spawning at all, and fix "not `Send`" by ending a value's scope before the await.
- You know `async fn` in traits is stable since 1.75 and exactly what it lacks: a nameable `Send` bound and `dyn` support; RTN and native `dyn` are unstable on 1.98.
- You choose between `impl Future + Send` in the trait, `trait_variant` and `async-trait`/`BoxFuture` by whether you need `Send`, both kinds of user, or `dyn`.
- You can quote the cost of boxing (one allocation, about 7 ns here) and box only for recursion, `dyn`, or a large future.
- You use `pin!` to poll a future by reference in a loop and never hand-write a pin projection in service code.
- You recognise "not general enough" errors as borrowed items inside a spawned stream or closure, and own the data.

## Check yourself

```quiz
- q: |-
    Does this compile?

    ```rust fails
    use std::sync::Arc;

    pub struct Cache;

    impl Cache {
        pub async fn refresh(&self, key: &str) {
            let _ = key;
        }
    }

    pub fn refresh_later(cache: Arc<Cache>, key: &str) {
        tokio::spawn(async move { cache.refresh(key).await });
    }
    ```
  options: ["No: `key` is borrowed, so the spawned future is not `'static`", "Yes, but it panics if `refresh_later` returns before the task runs", "No: `Cache` is not `Send` because it has no fields", "Yes: the `Arc` is moved into the task, so the future is `'static`"]
  answer: 0
  explanation: >-
    The async move block owns the Arc, but key is a &str with the caller's lifetime, and the future returned by refresh captures it. tokio::spawn requires 'static, so rustc reports that the borrowed data escapes. Taking key: String (or calling key.to_owned() before the spawn) fixes it. A unit struct is Send and Sync; Rust has no run-time check that would panic here.
- q: >-
    A crate publishes `pub trait Store { async fn get(&self, key: &str) -> Option<String>; }`. A service writes `fn warm<S: Store + Send + Sync + 'static>(s: Arc<S>)` that calls `tokio::spawn(async move { s.get("k").await })`. What happens?
  options: ["It fails: `async fn` is not allowed in public traits", "It fails: the future of `S::get` is not known to be `Send`", "It compiles, because `S: Send + Sync` makes its futures `Send` too", "It compiles, but only on a current-thread Tokio runtime"]
  answer: 1
  explanation: >-
    Each implementation's future is a separate anonymous type, and bounds on S say nothing about it; on stable 1.98 there is no syntax (return-type notation is unstable) to require it at the call site. The trait author should declare fn get(..) -> impl Future<Output = Option<String>> + Send, or provide a Send variant with trait_variant. async fn in public traits is allowed; rustc only warns through the async_fn_in_trait lint. The runtime flavour does not change tokio::spawn's Send bound.
- q: |-
    What happens when you build this?

    ```rust fails
    async fn depth(n: u32) -> u32 {
        if n == 0 { 0 } else { 1 + depth(n - 1).await }
    }

    #[tokio::main]
    async fn main() {
        println!("{}", depth(3).await);
    }
    ```
  options: ["E0106: a lifetime is missing on the return type", "It prints 3", "E0733: recursion in an async fn requires boxing", "It overflows the stack at run time"]
  answer: 2
  explanation: >-
    The future of depth would contain the future of depth, so its size would be infinite; rustc rejects it with E0733 and suggests indirection. Since Rust 1.77, writing Box::pin(depth(n - 1)).await is enough, and the program then prints 3. Nothing runs before compilation fails, and no references are involved.
- q: >-
    A service calls an `#[async_trait]` method once per HTTP request, and each request also makes a 2 ms database query. Measured here, a boxed call costs about 7 ns more than a native static call. What should a reviewer conclude?
  options: ["The boxing doubles request latency and must be removed first", "The boxing makes the futures non-Send and must be removed", "The boxing is negligible here; remove it only where it buys nothing", "The boxing leaks memory, because boxed futures are never freed"]
  answer: 2
  explanation: >-
    7 ns against 2 ms is under 0.001% of the request. The reasons to prefer native async traits are clarity and avoiding needless type erasure, and the cost matters in hot loops called millions of times per second. async-trait's futures are Send by default (and the box is freed when the future completes or is dropped).
- q: |-
    Inside a `loop { tokio::select! { … } }`, a reviewer sees this branch. What is wrong?

    ```rust fragment
    () = tokio::time::sleep(Duration::from_secs(5)) => break,
    ```

    The intent is "stop after 5 seconds in total", while another branch receives messages.
  options: ["The 5 seconds restart on every message, so a busy loop never stops", "Nothing: `select!` remembers the sleep between iterations", "The sleep must be `pin!`ned or it will not compile", "`select!` cannot contain a `break`, so it does not compile"]
  answer: 0
  explanation: >-
    Each iteration evaluates the expression again and creates a new Sleep, so every message resets the deadline. Create the sleep once before the loop, pin it with std::pin::pin! (Sleep is not Unpin), and poll &mut deadline in the branch. Written inline like this it compiles, because select! pins the futures it creates itself; break is allowed in a select! branch inside a loop.
```
