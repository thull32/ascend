---
slug: modules-visibility-and-semver
title: "Modules, visibility and semver: the public API is what you cannot take back"
description: Lay out a crate as a small public facade over a private module tree, choose between pub, pub(crate) and private on purpose, re-export what your API exposes, know which changes Cargo's semver rules call breaking (including the ones nobody expects), defend against them with non_exhaustive, private fields, default methods and cargo-semver-checks, and keep features additive.
minutes: 55
difficulty: hard
tags: [rust, modules, visibility, semver, api-design, cargo, features, languages]
---
A Python package exports everything. This one, a token-bucket rate limiter, follows the conventions a careful Python engineer uses to say otherwise:

```python
# throttle/__init__.py
from .bucket import TokenBucket

__all__ = ["TokenBucket"]

# throttle/bucket.py
import time
from ._util import clamp


class TokenBucket:
    def __init__(self, capacity: int, per_second: int):
        self.capacity = capacity
        self.per_second = per_second
        self._tokens = float(capacity)
        self._last = time.monotonic()
```

`__all__` and the underscores ask callers to keep out; nothing stops `bucket._tokens = 1e9`. Here is the same library after a first month of Rust:

```rust
//! A token-bucket rate limiter. (Each `mod` below is its own file in the
//! real crate: `src/bucket.rs`, `src/clock.rs`, `src/util.rs`.)

pub mod bucket {
    use crate::clock::{Clock, SystemClock};
    use crate::util::clamp_tokens;

    pub struct TokenBucket {
        pub capacity: u32,
        pub per_second: u32,
        pub tokens: f64,
        pub last_ms: u64,
        pub clock: Box<dyn Clock>,
    }

    impl TokenBucket {
        pub fn new(capacity: u32, per_second: u32) -> TokenBucket {
            let clock: Box<dyn Clock> = Box::new(SystemClock);
            TokenBucket {
                capacity,
                per_second,
                tokens: f64::from(capacity),
                last_ms: clock.now_ms(),
                clock,
            }
        }

        pub fn refill(&mut self) {
            let now = self.clock.now_ms();
            let elapsed = crate::clock::millis_between(self.last_ms, now);
            let added = elapsed as f64 * f64::from(self.per_second) / 1000.0;
            self.tokens = clamp_tokens(self.tokens + added, self.capacity);
            self.last_ms = now;
        }

        pub fn try_take(&mut self) -> bool {
            self.refill();
            if self.tokens >= 1.0 {
                self.tokens -= 1.0;
                true
            } else {
                false
            }
        }
    }
}

pub mod clock {
    use std::time::{SystemTime, UNIX_EPOCH};

    pub trait Clock {
        fn now_ms(&self) -> u64;
    }

    pub struct SystemClock;

    impl Clock for SystemClock {
        fn now_ms(&self) -> u64 {
            let since = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            since.as_millis() as u64
        }
    }

    pub fn millis_between(earlier: u64, later: u64) -> u64 {
        later.saturating_sub(earlier)
    }
}

pub mod util {
    pub fn clamp_tokens(tokens: f64, capacity: u32) -> f64 {
        tokens.min(f64::from(capacity))
    }
}
```

It compiles, clippy's default lints are silent, and the tests pass. A reviewer who maintains a published crate leaves four comments.

1. **Every `pub` here is a promise.** `throttle::util::clamp_tokens` is now public API; renaming or deleting it needs a new major version. Python's underscore was a request; Rust's `pub` is a grant, enforced in both directions.
2. **The paths are API too.** Users write `use throttle::bucket::TokenBucket`, so moving the file breaks them although the type did not change.
3. **Public fields give away the invariant and the future.** Any caller can set `tokens` above `capacity`, and any struct literal breaks the day a field is added. `refill` is a step of `try_take`, not an operation.
4. **`Box<dyn Clock>` decides a property nobody discussed.** Without `+ Send`, `TokenBucket` is not `Send` and cannot move into a spawned task, and adding the bound later breaks callers whose clock is not `Send`.

## The idiom: a small facade over a private tree

```rust
//! A token-bucket rate limiter.
//!
//! Everything is used from the crate root: `throttle::TokenBucket`.

// The tree is private; the paths inside it can change in any release.
mod bucket {
    use crate::clock::{Clock, SystemClock, millis_between};

    /// Allows `capacity` operations at once, refilled at `per_second`.
    pub struct TokenBucket {
        capacity: u32,
        per_second: u32,
        tokens: f64,
        last_ms: u64,
        clock: Box<dyn Clock + Send>,
    }

    impl TokenBucket {
        pub fn new(capacity: u32, per_second: u32) -> TokenBucket {
            TokenBucket::with_clock(capacity, per_second, SystemClock)
        }

        /// The same, reading time from `clock` (tests pass a fake).
        pub fn with_clock(
            capacity: u32,
            per_second: u32,
            clock: impl Clock + Send + 'static,
        ) -> TokenBucket {
            TokenBucket {
                capacity,
                per_second,
                tokens: f64::from(capacity),
                last_ms: clock.now_ms(),
                clock: Box::new(clock),
            }
        }

        pub fn try_take(&mut self) -> bool {
            self.refill();
            if self.tokens >= 1.0 {
                self.tokens -= 1.0;
                true
            } else {
                false
            }
        }

        fn refill(&mut self) {
            let now = self.clock.now_ms();
            let added =
                millis_between(self.last_ms, now) as f64 * f64::from(self.per_second) / 1000.0;
            self.tokens = (self.tokens + added).min(f64::from(self.capacity));
            self.last_ms = now;
        }
    }
}

mod clock {
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A source of milliseconds. Implement it to control time in tests.
    pub trait Clock {
        fn now_ms(&self) -> u64;
    }

    /// Wall-clock time.
    pub struct SystemClock;

    impl Clock for SystemClock {
        fn now_ms(&self) -> u64 {
            let since = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            since.as_millis() as u64
        }
    }

    // Shared inside the crate, invisible outside it.
    pub(crate) fn millis_between(earlier: u64, later: u64) -> u64 {
        later.saturating_sub(earlier)
    }
}

// The public API: three names, at the root.
pub use bucket::TokenBucket;
pub use clock::{Clock, SystemClock};
```

The public API is now three names: `TokenBucket` with three methods, `Clock`, `SystemClock`. Everything else can change in a patch release. Three mechanisms make that true.

**Privacy is checked, per module.** The Rust Reference ("Visibility and privacy") has two rules: a private item may be used by its own module and that module's descendants; a public item from anywhere that can reach all its ancestor modules, or through a re-export. A `pub` struct's fields stay private unless marked, even to the parent module:

```rust fails
mod bucket {
    pub struct TokenBucket {
        pub capacity: u32,
        tokens: f64,
    }
}

// The crate root is bucket's parent, not bucket: `tokens` is out of reach.
pub fn full(capacity: u32) -> bucket::TokenBucket {
    bucket::TokenBucket {
        capacity,
        tokens: f64::from(capacity),
    }
}
```

```text
error[E0451]: field `tokens` of struct `TokenBucket` is private
  --> src/lib.rs:12:9
   |
10 |     bucket::TokenBucket {
   |     ------------------- in this type
11 |         capacity,
12 |         tokens: f64::from(capacity),
   |         ^^^^^^ private field
```

(A `dead_code` warning came first and is trimmed.) Go enforces the same idea with a capital letter and an `internal/` directory ([Go packages and naming](/learn/go/the-go-way/packages-and-naming)); Rust's unit is the module, and its default is private. So construction goes through `new` and `with_clock`, the only places where an invariant such as `tokens <= capacity` can be established.

**`pub use` re-exports.** `pub use bucket::TokenBucket;` makes `throttle::TokenBucket` a public path to a type in a private module; the Reference describes it as short-circuiting the "privacy chain". The re-export is the promise; the module path is not. Rustdoc documents such items where they are re-exported, so the crate's front page lists exactly three names.

**`mod` declares, `use` imports.** `mod clock;` puts a module in the tree, once; `use` brings a name into scope, as often as needed. Paths are relative to the current module unless they start with `crate::`, `super::`, `self::` or a crate name. A Python package's tree is its directory; a Rust file that no `mod` declares is not compiled at all.

### Where the files go

For `mod clock;`, the compiler looks for `src/clock.rs` or `src/clock/mod.rs` (both is an error). Since the 2018 edition (Rust 1.31), `clock.rs` may have children in `clock/`; before, a module with children had to be `mod.rs`. The Book ("Alternate File Paths") calls `mod.rs` the "older style, still supported", whose drawback is an editor full of tabs named `mod.rs`. New code uses `clock.rs` plus `clock/`. This repository uses the older style (seven `mod.rs` files across `crates/core` and `crates/api`). Clippy's `mod_module_files` and `self_named_module_files` (both `restriction`) enforce either choice; rewriting a working codebase to switch buys nothing.

## Visibility levels, and the rule that picks one

| Visibility | Who can use it | Use it for |
|---|---|---|
| private (no keyword) | This module and its children | The default: every helper, every field with an invariant |
| `pub(super)` | The parent module and its descendants | A helper a sibling module needs, in a deep tree; rare |
| `pub(crate)` | Anywhere in this crate | Code shared between modules that is not API |
| `pub(in crate::a::b)` | Inside that ancestor module | Rare; a large crate's subsystem boundary |
| `pub`, reachable from the root | Every crate that depends on you | The API, and nothing else |

The rule: **private by default, `pub(crate)` for sharing inside the crate, `pub` only for what you will support across major versions** (restricted visibility has been stable since Rust 1.18). One subtlety: `pub` inside a private module is not API, since nobody outside can reach it, but it reads like API and becomes API the day the module is made `pub`. Rustc's `unreachable_pub` lint, allowed by default, finds it:

```rust
#![warn(unreachable_pub)]

mod clock {
    pub fn millis_between(earlier: u64, later: u64) -> u64 {
        later.saturating_sub(earlier)
    }
}

pub fn elapsed_ms(earlier: u64, later: u64) -> u64 {
    clock::millis_between(earlier, later)
}
```

```text
warning: unreachable `pub` item
 --> src/lib.rs:4:5
  |
4 |     pub fn millis_between(earlier: u64, later: u64) -> u64 {
  |     ---^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
  |     |
  |     help: consider restricting its visibility: `pub(crate)`
  |
  = help: or consider exporting it for use by other crates
```

With the lint on, `pub` in a library means exactly "exported". Its relatives on clippy 0.1.98, all `restriction`: `partial_pub_fields`, `exhaustive_structs` and `exhaustive_enums` (a public type without `#[non_exhaustive]`), and `pub_use`. Rustc's `private_interfaces` and `private_bounds` (warn by default since 1.74) catch the opposite mistake, a public signature mentioning a type others cannot name. And a `pub use` cannot widen a `pub(crate)` item (E0364, "only public within the crate, and cannot be re-exported outside"), so every exported name is declared public twice: where it is defined and where it is exported.

## Re-exports: the facade, preludes, and your dependencies' types

The facade is the ecosystem's standard shape. `tokio::spawn` is declared in `tokio::task` and re-exported at the root; axum 0.8.9 re-exports `Json` and `Extension` from private modules, and `Error` from a separate crate, `axum_core`, so users never learn that axum is two crates. That is the payoff: with public paths decoupled from the tree, a library can split or merge crates without a major release.

A **prelude** is a module of re-exports meant for a glob import, for traits that must be in scope for methods to resolve: `use rayon::prelude::*;`, `use std::io::prelude::*;`. The Cargo Book's SemVer chapter names its cost: a new trait picked up by a glob can make an existing method call ambiguous. The book does not count that as breaking, because "glob imports are a known forwards-compatibility hazard", and advises against globbing external crates. A crate with five types and no traits needs no prelude.

**Re-export the dependencies your API exposes.** When a public signature mentions another crate's type, that crate's major version is part of your API. reqwest re-exports `http::StatusCode` and `url::Url`; axum re-exports the whole `http` crate. Users who name the types through the re-export get the version you compiled against; users who add the dependency themselves can pick another major version. Here `pricing` depends on `money` 1.4 and returns `money::Cents`, and the application depends on `money` 2.0 (paths shortened):

```text
error[E0308]: mismatched types
 --> src/main.rs:5:24
  |
5 |     let total: Cents = pricing::total(&lines);
  |                -----   ^^^^^^^^^^^^^^^^^^^^^^ expected `Cents`, found `money::Cents`
  |                |
  |                expected due to this
  |
note: there are multiple different versions of crate `money` in the dependency graph
 --> …/money-2/src/lib.rs:2:1
  |
2 | pub struct Cents(pub i64);
  | ^^^^^^^^^^^^^^^^ this is the expected type
  |
 ::: …/money-1/src/lib.rs:2:1
  |
2 | pub struct Cents(pub i64);
  | ---------------- this is the found type
  = help: you can use `cargo tree` to explore your dependency tree
```

(A second error, for the argument, is trimmed.) Two identical definitions from two crates are two types. The API Guidelines' C-STABLE ("Public dependencies of a stable crate are stable") follows: a 1.0 crate exposing a 0.x dependency must release a major version whenever that dependency does. The [thiserror lesson](/learn/rust/errors-and-types/library-errors-with-thiserror) applied this to error types and showed how to keep a dependency out of a signature; re-export it when its type *is* the point of your API, as `http::Request` is for axum.

## The public API is everything a downstream crate can rely on

"Public" is wider than the `pub` items, and each entry below has broken a release:

- **Names and paths**: every item reachable from the root, by every path, including re-exports.
- **Fields and variants**: a public field's type; whether a struct can be built with a literal; whether a `match` on an enum can be exhaustive.
- **Trait implementations**: derived and written, including blanket impls. Removing `Clone` or `Debug` breaks callers who used it.
- **Auto traits**: `Send`, `Sync`, `Unpin`, `UnwindSafe`. They are implemented for a type when every field implements them, so a private field decides a public property ([the standard traits](/learn/rust/traits-and-api-design/the-standard-traits) covers the mechanism).
- **What `impl Trait` reveals**: the hidden type's auto traits, below.
- **Generic bounds**: what a caller must provide. Adding a bound takes options away.
- **Features**: which ones exist, and what each turns on.
- **The minimum Rust version** (MSRV) and supported platforms.
- **Behaviour**: what a function returns for a given input, and what it documents. No tool checks this half; tests and changelogs do.

A function returning `impl Iterator<Item = String>` hides its concrete type, but not that type's auto traits: they leak through to the caller. In version 1.0, `denied_keys` below returned `self.denied.to_vec().into_iter()`. Version 1.1 shares the list through an `Rc` to avoid the copy; the signature is identical, and a downstream task stops compiling:

```rust fails
use std::rc::Rc;

pub struct Limiter {
    denied: Rc<Vec<String>>,
}

impl Limiter {
    /// Keys denied so far. 1.0 returned `self.denied.to_vec().into_iter()`;
    /// 1.1 shares the list instead of copying it.
    pub fn denied_keys(&self) -> impl Iterator<Item = String> + use<> {
        let shared = Rc::clone(&self.denied);
        (0..shared.len()).map(move |i| shared[i].clone())
    }
}

// Downstream: a task that reports denied keys.
pub fn report(limiter: &Limiter) {
    let keys = limiter.denied_keys();
    tokio::spawn(async move {
        for key in keys {
            println!("denied: {key}");
        }
    });
}
```

```text
error[E0277]: `Rc<Vec<String>>` cannot be sent between threads safely
   --> src/lib.rs:19:5
    |
(the span drawing over the spawn call trimmed)
    = help: within `{async block@src/lib.rs:19:18: 19:28}`, the trait `Send` is not implemented for `Rc<Vec<String>>`
note: required because it's used within this closure
   --> src/lib.rs:12:31
    |
 12 |         (0..shared.len()).map(move |i| shared[i].clone())
    |                               ^^^^^^^^
note: required because it appears within the type `Map<std::ops::Range<usize>, {closure@src/lib.rs:12:31: 12:39}>`
note: required because it appears within the type `impl Iterator<Item = String>`
   --> src/lib.rs:10:34
    |
 10 |     pub fn denied_keys(&self) -> impl Iterator<Item = String> + use<> {
    |                                  ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
(the notes for the async block and tokio::spawn's `Send` bound trimmed)
```

This is known as auto trait leakage; without it, no `impl Iterator` could move into a task unless its signature said `+ Send`. So which auto traits the hidden type has is part of the contract, like what it captures ([lesson 1](/learn/rust/traits-and-api-design/traits-generics-and-dyn)). Where a returned value must cross threads, say so: with `impl Iterator<Item = String> + Send` in the signature, the `Rc` fails to compile in the library, not in a user's build.

## Semver, as Cargo reads it

The Cargo Book ("Specifying Dependencies", "Default requirements") defines compatible versions as those whose left-most non-zero component is the same: `1.2` means `>=1.2.0, <2.0.0`, `0.2` means `>=0.2.0, <0.3.0`, and `0.0.3` means exactly `0.0.3`. The SemVer specification promises nothing before 1.0; Cargo treats `0.y.z` as if `y` were the major version, so a `0.x` crate has the same obligations one digit to the right. And `cargo update` moves users from 1.2.0 to 1.9.4 without asking, so a breaking change published as a minor version lands in other people's builds on their next update.

What counts as breaking is in the Cargo Book's chapter "SemVer Compatibility". It sorts changes into **major**, **minor** and **possibly-breaking** ("some projects may consider major and others consider minor"), grouped under API compatibility (items, types, structs, enums, traits, implementations, generics, functions, attributes) and tooling and environment (MSRV, platforms, lints, Cargo features). Removing or renaming a public item is major and adding one is minor, as expected. Here is a draft of `throttle` 1.1 in which the author only *added* things:

```rust
//! throttle 1.1.0, as first drafted: every change is an addition.
use std::collections::HashMap;
use std::fmt::Display;
use std::rc::Rc;

pub struct Limits {
    pub per_second: u32,
    pub burst: u32,
    pub window_ms: u64, // 1.1: configurable window
}

pub enum Decision {
    Allow,
    Deny,
    Throttle { retry_after_ms: u64 }, // 1.1: a softer answer
}

pub trait Store {
    fn get(&self, key: &str) -> Option<u32>;
    fn set(&mut self, key: &str, count: u32);
    fn reset(&mut self, key: &str); // 1.1: unblock a key
}

pub struct Limiter<S> {
    store: S,
    limits: Limits,
    denied: Rc<Vec<String>>, // 1.1: shared, to stop copying it
}

impl<S: Store> Limiter<S> {
    pub fn new(store: S, limits: Limits) -> Self {
        Limiter {
            store,
            limits,
            denied: Rc::default(),
        }
    }

    // 1.1: `Display`, so the key can be logged
    pub fn hit<K: AsRef<str> + Display>(&mut self, key: K) -> Decision {
        let key = key.as_ref();
        let n = self.store.get(key).unwrap_or(0) + 1;
        self.store.set(key, n);
        if n <= self.limits.burst {
            Decision::Allow
        } else {
            Rc::make_mut(&mut self.denied).push(key.to_string());
            Decision::Deny
        }
    }

    pub fn denied_keys(&self) -> impl Iterator<Item = String> + use<S> {
        let shared = Rc::clone(&self.denied);
        (0..shared.len()).map(move |i| shared[i].clone())
    }
}

#[derive(Default)]
pub struct MemoryStore(HashMap<String, u32>);

impl Store for MemoryStore {
    fn get(&self, key: &str) -> Option<u32> {
        self.0.get(key).copied()
    }

    fn set(&mut self, key: &str, count: u32) {
        self.0.insert(key.to_string(), count);
    }

    fn reset(&mut self, key: &str) {
        self.0.remove(key);
    }
}
```

A downstream crate that implements `Store` for its Redis client, builds `Limits` with a literal, matches on `Decision`, needs its limiter to be `Send` and passes its own `UserId` key type compiled against 1.0 and failed against this draft:

```text
error[E0046]: not all trait items implemented, missing: `reset`
error[E0063]: missing field `window_ms` in initializer of `Limits`
error[E0277]: `Rc<Vec<String>>` cannot be sent between threads safely
error[E0277]: `Rc<Vec<String>>` cannot be sent between threads safely
error[E0063]: missing field `window_ms` in initializer of `Limits`
error[E0277]: `UserId` doesn't implement `std::fmt::Display`
```

With those fixed, a seventh appeared: `E0004: non-exhaustive patterns: Decision::Throttle { .. } not covered`. Each change has a defence that would have made the same feature a minor release:

| The change | The Cargo Book's rule | The defence, from day one |
|---|---|---|
| A public field on a struct whose fields are all public | Major: "adding a public field when no private field exists" | `#[non_exhaustive]` on the struct and a constructor (the book's own mitigation), or private fields |
| A variant on an enum | Major: "adding new enum variants (without `non_exhaustive`)" | `#[non_exhaustive]` on the enum; on a fieldless enum, new variants stay fieldless (see below) |
| A trait method without a body | Major: "adding a non-defaulted trait item" | A default body; or seal the trait ([the API Guidelines lesson](/learn/rust/traits-and-api-design/the-api-guidelines)) |
| `+ Display` on `hit`'s parameter | Major: "tightening generic bounds" | Put new bounds on a new method, or on a separate `impl` block that only that method needs |
| An `Rc` field, so `Limiter` is no longer `Send` | Not listed as a rule; the book's examples mention `Send` only once | A test asserting the auto traits (C-SEND-SYNC); `Arc`, or no sharing |
| The same `Rc` leaking through `impl Iterator` | Not listed either | The same test, applied to the returned value |
| A public dependency's major version bump | Not in this chapter; C-STABLE in the API Guidelines | Keep dependencies out of signatures, or re-export them and bump with them |

Two of the surprises are not rules in the chapter at all: it is a list of known cases, not a definition. And some "minor" entries carry footnotes: adding a defaulted trait method is **possibly-breaking** (it can make a call ambiguous with another trait's method of the same name), and so is raising the MSRV, which the book recommends treating as minor.

### The tools that make additions minor

**`#[non_exhaustive]`** (stable since Rust 1.40) stops other crates from building a struct with a literal or destructuring it without `..`, and makes them add a wildcard arm to every `match` on an enum; new fields and variants become minor. Inside the defining crate it does nothing, so your own matches stay exhaustive. Adding it to a shipped type is itself major ("adding `non_exhaustive` to an existing enum, variant, or struct with no private fields"), so it goes on at the first release, on types that will grow: errors, configuration, results. It costs callers a wildcard arm and their struct literals, so a type complete by definition, such as `Ordering`, stays exhaustive.

**Private fields with a constructor** do the same for a struct and keep its invariants. **Default bodies** let a trait grow. **Bounds on `impl` blocks**, not on the struct, keep one method's needs from spreading to the rest (the API Guidelines' C-STRUCT-BOUNDS makes the same point for derived traits).

**`cargo-semver-checks`** compares the public API, read from rustdoc's JSON output, with a baseline (by default the latest release on crates.io). On the draft above (version 0.52.0, a local 1.0 baseline, 0.6 s) it ran 208 checks and reported five failures: `auto_trait_impl_removed`, `constructible_struct_adds_field`, `enum_variant_added`, `trait_method_added`, and one I had not thought of, `enum_discriminants_undefined_variant_fields`: a variant with fields breaks a downstream `Decision::Allow as u8`, which `#[non_exhaustive]` does not prevent ("Try it locally"). It missed the tightened bound and the `impl Iterator` that stopped being `Send`. Its README's FAQ says as much ("Will `cargo-semver-checks` catch every semver violation?" No, not yet), listing type changes, generics and feature-dependent changes among the gaps, and says the project is working towards being merged into Cargo. Run it in CI (the [CI lesson](/learn/rust/tooling-and-production/clippy-rustfmt-and-ci) has the recipe), with auto-trait assertions and a downstream-style test for the rest. Its authors measured the problem in [Semver violations are common, better tooling is the answer](https://predr.ag/blog/semver-violations-are-common-better-tooling-is-the-answer/) (Tomasz Nowak, Predrag Gruevski and others, 2023): across 14,389 minor and patch releases of the 1000 most-downloaded library crates, more than 1 crate in 6 had broken semver at least once, and about 1 release in 31 had a violation. They do not blame the maintainers; the rules are too subtle for anything but a mechanical defence.

## Features are API too

The mechanics of features (unification, the resolvers, `default-features = false` and its caveat, `dep:` for optional dependencies since Rust 1.60) are in the [workspaces and features lesson](/learn/rust/tooling-and-production/cargo-workspaces-and-features). The API consequence is one rule from the Cargo Book's "Features" chapter: Cargo builds each dependency once with the union of the features anyone in the graph asked for, so features must be **additive**. A feature may add items, never remove or change one, because the crate that turns it on is not the only crate that sees it. This one breaks the rule:

```rust
#[cfg(not(feature = "compact"))]
pub type Id = u64;
#[cfg(feature = "compact")]
pub type Id = u32;

pub fn parse(s: &str) -> Option<Id> {
    s.parse().ok()
}
```

An analytics crate enables `compact` to halve its ids. A billing crate writes `let id: u64 = ids::parse(raw)?;` and builds on its own. An application that depends on both fails, in a crate nobody changed:

```text
error[E0308]: `?` operator has incompatible types
 --> billing/src/lib.rs:3:19
  |
3 |     let id: u64 = ids::parse(raw)?;
  |                   ^^^^^^^^^^^^^^^^ expected `u64`, found `u32`
  |
  = note: `?` operator cannot convert from `u32` to `u64`
```

The feature changed a public type: a breaking change any other crate could apply to billing at any time. The additive version adds a second type, `CompactId`, and changes nothing when off ("Try it locally" builds all four crates). The other feature rules follow from features being API:

- **Adding a feature is minor; removing one is major**, as is "removing a feature from a feature list if that changes functionality or public items". The "Features" chapter adds that moving existing public code behind a feature, even a default one, does not belong in a minor release: users with `default-features = false` lose it.
- **Do not gate core types behind features**, or signatures depend on the configuration. Gate integrations (`serde` impls, a `tokio` adapter).
- **Name features for what they add** (API Guidelines, C-FEATURE): `serde`, not `use-serde`, and never a negative such as `no-std`, which cannot be additive.
- **Document them** in the crate docs. Many crates mark gated items with `#[cfg_attr(docsrs, doc(cfg(feature = "derive")))]`, rendered on docs.rs as "available on crate feature `derive` only"; `doc(cfg)` is still unstable on Rust 1.98, which is why it hides behind the `docsrs` cfg that only docs.rs's nightly build sets.

A **workspace** is several crates with one `Cargo.lock` and one target directory; features unify across the members built in one command, which is how `compact` reached billing. The tooling lesson owns workspace layout and when a module should become a crate.

## This repository, read as an example

This app ([Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) traces a request through it) is a workspace of crates nobody else depends on: `crates/core` and `crates/api` both say `publish = false`, and that changes what `pub` means. `ascend-core` declares nine public modules and re-exports two names:

```rust repo:crates/core/src/lib.rs
pub use config::Config;
pub use error::{AppError, AppResult};
```

Its modules are `pub` because `crates/api` calls them, and the API crate's are `pub` because its integration tests build the real router. Every consumer is in this repository and changes in the same commit, so there is no semver to protect: `pub` marks a dependency direction, not a promise. The crate boundary enforces the rule that matters, that core has no HTTP types: its `Cargo.toml` has no axum.

Inside a crate, `pub(crate)` is used as the rule says. Submissions compute test verdicts, and the reference-solution checker in a sibling module needs the same function:

```rust repo:crates/core/src/services/submissions.rs
/// Compares each case's returned value with the expected one. A case the run
/// never reached fails with the reason the run stopped.
pub(crate) fn verdicts(tests: &[TestCase], outcome: &Outcome) -> Vec<TestVerdict> {
```

A test helper is shared the same way, and compiled only for tests:

```rust repo:crates/core/src/content/loader.rs
/// Builds a curriculum from `(path relative to content/, text)` pairs; how
/// unit tests make a small curriculum without touching the filesystem.
#[cfg(test)]
pub(crate) fn curriculum_from_files<'a>(
```

The builder crate (`crates/builder`, which compiles learners' exercises) is the textbook facade: private modules, two re-exports, and one feature-gated public module, the HTTP service:

```rust repo:crates/builder/src/lib.rs
mod builder;
mod caches;
mod diagnostics;
mod go;
mod process;
mod rust;
#[cfg(feature = "server")]
pub mod service;
mod silencing;
mod workspace;

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use builder::Builder;
pub use caches::CacheTrim;
```

`ascend-core` and `ascend-api` see `Builder`, `CacheTrim` and the request and result types declared at the root; how the builder runs `clippy-driver` or kills process groups is invisible to them.

## What the community settled on, and where it still argues

Settled: privacy by default; a public surface designed as a facade, not exposed as a file tree; the Cargo Book's SemVer chapter as the reference; `#[non_exhaustive]` on types that will grow; C-STABLE; additive features. Three arguments are live.

**`pub(crate)` or `pub` inside a private module.** Rustc's `unreachable_pub` asks for `pub(crate)`. Clippy's `redundant_pub_crate` (`nursery`, off by default) says the opposite, on the same code:

```text
warning: pub(crate) function inside private module
 --> src/lib.rs:4:5
  |
4 |     pub(crate) fn millis_between(earlier: u64, later: u64) -> u64 {
  |     ----------^^^^^^^^^^^^^^^^^^
  |     |
  |     help: consider using: `pub`
```

For `pub`: the module's privacy already bounds the item. For `pub(crate)`: the line tells a reviewer the truth without reading the tree, and stays true if the module is made public. This course sides with `unreachable_pub` for libraries, turned on in `[lints.rust]`, so that `pub` means exported. In an application nothing is exported; be consistent.

**`mod.rs` or `foo.rs`.** The Book prefers `foo.rs` plus `foo/`; older codebases (this one included) use `mod.rs`. Pick one per repository and enforce it with clippy.

**Staying at 0.x.** Widely used crates stay below 1.0 for years (this repository depends on `tower` 0.5, `itertools` 0.15 and `rand` 0.10), and Cargo's rules still let them say which releases break. For 1.0: it states an intent to stay compatible. Against: a 1.0 crate exposing 0.x dependencies cannot honour it (C-STABLE). This course's position: the discipline matters more than the number. Publish 1.0 when the surface is designed as above and checked in CI, then bump the major version when the rules say so, not when it feels big.

## When to break the rule

- **Applications and unpublished workspace crates** may make modules `pub` for a sibling crate: the promise is to yourselves, and the compiler finds every caller.
- **Plain data** whose fields *are* its meaning (a coordinate, a configuration record) keeps public fields, with `#[non_exhaustive]` if it may grow.
- **Macro support**: an exported macro expands in the caller's crate, so what it calls must be public; such items go in a `#[doc(hidden)] pub mod __private`, outside the semver promise (thiserror's `__private21`, seen in the thiserror lesson's expansion).
- **Before the first user** (`0.0.x`, where every release is breaking), move fast; the defences cost nothing before the first release and a major version after it.

## How it fails in production

**Symptom: CI for an unchanged service fails on Monday with E0046, E0063 or E0277 in code nobody touched.** Diagnosis: dependencies resolved fresh (no committed lockfile, or a scheduled `cargo update`) picked up a minor release containing one of the changes in the table; `cargo tree -i <crate>` shows the new version, and its changelog rarely mentions the break, because its author did not know. Fix: `cargo update -p <crate> --precise <previous>`, report it upstream so the release can be yanked, commit the lockfile. As the maintainer: yank, re-release as a major version or rework as an addition, and add cargo-semver-checks to CI.

**Symptom: a crate that builds and tests cleanly fails inside an application, with a type error in its own code.** Diagnosis: a non-additive feature turned on elsewhere in the graph, as with `ids`; `cargo tree -e features -i <crate>` shows who. Fix: make the feature additive; until then the application can only avoid the combination.

**Symptom: "expected `Cents`, found `money::Cents`" after an upgrade.** Diagnosis: two major versions of a public dependency in one graph, because a library exposes the type and the application upgraded first; `cargo tree -d` lists the duplicate. Fix: name the type through the library's re-export, or wait for its release on the new major version; for the library, C-STABLE.

## What a reviewer flags

- **`pub mod` on a library's internal modules, or `pub` items users were never meant to reach.** Make the tree private, re-export the API at the root, and turn on `unreachable_pub`.
- **Public fields on a type with an invariant.** Private fields and a constructor.
- **A new public enum, error type or configuration struct without `#[non_exhaustive]`.** It cannot be added later without a major release.
- **A new required method on a public trait in a minor release.** A default body, or a sealed trait.
- **A bound added to an existing public function or `impl` block.** Put it on the new method's own `impl` block.
- **A new `Rc`, `RefCell`, raw pointer or non-`Send` trait object in a public type**, including one captured by a returned `impl Trait`. Add a test that asserts `Send` and `Sync` for the public types.
- **A dependency's type in a public signature without a re-export**, or from a 0.x crate in a 1.x API.
- **A feature that removes, renames or changes anything**, or a core type behind a feature.

## Exercises

```exercise
id: release-a-minor-version
title: "Fix it: ship 1.4 without breaking 1.3's users"
prompt: |
  The limiter crate is about to release 1.4, a minor version. It adds four things: a
  `Store::reset` method (forget a key), `Limiter::unblock` (which calls it), an `on_deny`
  callback, and a `debug_dump` method for an operator's endpoint. The draft compiles on its own,
  but the test file includes code that users wrote against 1.3, and that code no longer compiles:
  a store implemented downstream, which has no `reset` and does not implement `Debug`, and a
  limiter moved into a spawned task.

  Keep every 1.4 addition, with the names and behaviour the tests use, and make the release
  compatible: nothing a 1.3 user wrote may need to change. The default `reset` sets the key's
  count to zero. Do not implement `Send` by hand.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;
    use std::fmt::Debug;

    /// Where a limiter keeps its counts. Users implement it for their own stores.
    pub trait Store {
        fn get(&self, key: &str) -> Option<u32>;
        fn set(&mut self, key: &str, count: u32);
        /// New in 1.4: forget a key's count.
        fn reset(&mut self, key: &str);
    }

    #[derive(Debug, Default)]
    pub struct MemoryStore {
        counts: HashMap<String, u32>,
    }

    impl Store for MemoryStore {
        fn get(&self, key: &str) -> Option<u32> {
            self.counts.get(key).copied()
        }

        fn set(&mut self, key: &str, count: u32) {
            self.counts.insert(key.to_string(), count);
        }

        fn reset(&mut self, key: &str) {
            self.counts.remove(key);
        }
    }

    /// Allows each key `burst` hits, then denies it.
    pub struct Limiter<S> {
        store: S,
        burst: u32,
        on_deny: Option<Box<dyn Fn(&str)>>,
    }

    impl<S: Store + Debug> Limiter<S> {
        pub fn new(store: S, burst: u32) -> Self {
            Limiter {
                store,
                burst,
                on_deny: None,
            }
        }

        /// Counts a hit for `key`; returns whether it is allowed.
        pub fn hit(&mut self, key: &str) -> bool {
            let count = self.store.get(key).unwrap_or(0) + 1;
            self.store.set(key, count);
            let allowed = count <= self.burst;
            if !allowed && let Some(callback) = &self.on_deny {
                callback(key);
            }
            allowed
        }

        /// New in 1.4: calls `callback` with the key each time a hit is denied.
        pub fn on_deny(mut self, callback: impl Fn(&str) + 'static) -> Self {
            self.on_deny = Some(Box::new(callback));
            self
        }

        /// New in 1.4: lets a blocked key through again.
        pub fn unblock(&mut self, key: &str) {
            self.store.reset(key);
        }

        /// New in 1.4: the store's state, for an operator's debug endpoint.
        pub fn debug_dump(&self) -> String {
            format!("{:?}", self.store)
        }
    }
test_file:
  rust: |
    use exercise::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    // ---- Downstream code written against 1.3. It must compile unchanged. ----

    /// A store written by a user of the crate. It does not implement `Debug`.
    #[derive(Default)]
    struct CountingStore {
        counts: HashMap<String, u32>,
        writes: u32,
    }

    impl Store for CountingStore {
        fn get(&self, key: &str) -> Option<u32> {
            self.counts.get(key).copied()
        }

        fn set(&mut self, key: &str, count: u32) {
            self.writes += 1;
            self.counts.insert(key.to_string(), count);
        }
    }

    #[test]
    fn allows_up_to_the_burst_then_denies() {
        let mut limiter = Limiter::new(MemoryStore::default(), 2);
        let got: Vec<bool> = (0..3).map(|_| limiter.hit("alice")).collect();
        assert_eq!(
            got,
            [true, true, false],
            "burst 2: two hits allowed, the third denied"
        );
    }

    #[test]
    fn a_store_written_downstream_still_works() {
        let mut limiter = Limiter::new(CountingStore::default(), 1);
        assert!(limiter.hit("bob"), "the first hit is within the burst");
        assert!(!limiter.hit("bob"), "the second hit is over the burst");
    }

    #[tokio::test]
    async fn a_limiter_can_move_into_a_spawned_task() {
        let mut limiter = Limiter::new(MemoryStore::default(), 1);
        let task = tokio::spawn(async move { limiter.hit("carol") });
        assert!(task.await.unwrap(), "the first hit is within the burst");
    }

    // ---- New in 1.4. ----

    #[test]
    fn unblock_lets_a_denied_key_through_again() {
        let mut limiter = Limiter::new(MemoryStore::default(), 1);
        limiter.hit("dave");
        assert!(!limiter.hit("dave"), "the second hit is over the burst");
        limiter.unblock("dave");
        assert!(limiter.hit("dave"), "after unblock, the key starts again");
    }

    #[test]
    fn a_downstream_store_gets_reset_without_writing_it() {
        let mut store = CountingStore::default();
        store.set("erin", 5);
        store.reset("erin");
        assert_eq!(
            store.get("erin"),
            Some(0),
            "by default, reset sets the count to zero"
        );
    }

    #[test]
    fn on_deny_is_told_which_key_was_denied() {
        let denied = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&denied);
        let mut limiter = Limiter::new(MemoryStore::default(), 1)
            .on_deny(move |key| seen.lock().unwrap().push(key.to_string()));
        limiter.hit("frank");
        limiter.hit("frank");
        limiter.hit("grace");
        assert_eq!(*denied.lock().unwrap(), ["frank"]);
    }

    #[test]
    fn debug_dump_shows_the_counts() {
        let mut limiter = Limiter::new(MemoryStore::default(), 3);
        limiter.hit("heidi");
        let dump = limiter.debug_dump();
        assert!(
            dump.contains("\"heidi\": 1"),
            "expected heidi's count in {dump}"
        );
    }
forbid:
  - pattern: '\bunsafe\b'
    message: "An `unsafe impl Send` promises what the compiler could not check. Make the field that broke `Send` send-safe instead."
hints:
  - "Read each compile error as a rule from the Cargo Book's SemVer chapter: a trait method without a default, a tightened bound, an auto trait that went away."
  - "A trait method with a body is a minor change: `fn reset(&mut self, key: &str) { self.set(key, 0); }`. `MemoryStore` can still override it."
  - "`Box<dyn Fn(&str)>` is not `Send`, so neither is `Limiter`. The callback needs `+ Send`, in the field and in `on_deny`'s parameter. If clippy calls the field's type too complex, give it a `type` alias."
  - "Only `debug_dump` needs `S: Debug`. Move it into its own `impl<S: Store + Debug> Limiter<S>` block and drop the bound from the main one."
time_limit_ms: 3000
```

```exercise
id: room-to-grow
title: "Make it idiomatic: leave room for 1.1 before releasing 1.0"
prompt: |
  This search index is about to be published as 1.0. Every test passes. The test file is code
  your users already wrote against the 0.9 release candidate, and it must keep compiling. Before
  the release, the reviewer asks you to make sure that the changes planned for 1.x can be minor
  releases: new match modes, new fields on search results, and a different representation of
  the index.

  Decide per type. A type that is plain data callers read stays readable, but must be able to
  grow. A type with invariants (each id listed once per word, a document count that matches what
  was added) keeps its representation to itself.

  Done when the tests still pass and clippy is quiet with `exhaustive_structs` and
  `exhaustive_enums` added, and `Index` has no public fields.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;

    /// How a query term matches a word in a document.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Match {
        Exact,
        Prefix,
    }

    /// One search result. Callers read its fields.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Hit {
        pub id: u64,
        pub score: u32,
    }

    /// An in-memory full-text index.
    #[derive(Debug, Default)]
    pub struct Index {
        /// Word -> the ids of the documents that contain it, each id once.
        pub postings: HashMap<String, Vec<u64>>,
        /// How many documents have been added.
        pub documents: usize,
    }

    impl Index {
        pub fn new() -> Self {
            Index::default()
        }

        pub fn add(&mut self, id: u64, text: &str) {
            for word in text.split_whitespace() {
                let ids = self.postings.entry(word.to_lowercase()).or_default();
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            self.documents += 1;
        }

        pub fn len(&self) -> usize {
            self.documents
        }

        pub fn is_empty(&self) -> bool {
            self.documents == 0
        }

        /// Documents containing `term`, best first: the score is how many
        /// distinct words of the document matched.
        pub fn search(&self, term: &str, how: Match) -> Vec<Hit> {
            let term = term.to_lowercase();
            let mut scores: HashMap<u64, u32> = HashMap::new();
            for (word, ids) in &self.postings {
                let matched = match how {
                    Match::Exact => *word == term,
                    Match::Prefix => word.starts_with(&term),
                };
                if matched {
                    for id in ids {
                        *scores.entry(*id).or_default() += 1;
                    }
                }
            }
            let mut hits: Vec<Hit> = scores
                .into_iter()
                .map(|(id, score)| Hit { id, score })
                .collect();
            hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.id.cmp(&b.id)));
            hits
        }
    }
test_file:
  rust: |
    use exercise::*;

    // Downstream code, written against 0.9. It must keep compiling after 1.0.

    fn sample() -> Index {
        let mut index = Index::new();
        index.add(1, "Rust traits and generics");
        index.add(2, "Python generators");
        index.add(3, "Rust macros: generic code generation");
        index
    }

    fn ids_and_scores(hits: &[Hit]) -> Vec<(u64, u32)> {
        hits.iter().map(|hit| (hit.id, hit.score)).collect()
    }

    fn describe(how: Match) -> &'static str {
        match how {
            Match::Exact => "whole words",
            Match::Prefix => "word starts",
            _ => "other",
        }
    }

    #[test]
    fn exact_search_finds_whole_words_only() {
        let hits = sample().search("rust", Match::Exact);
        assert_eq!(ids_and_scores(&hits), [(1, 1), (3, 1)]);
    }

    #[test]
    fn prefix_search_scores_each_matching_word() {
        let hits = sample().search("gener", Match::Prefix);
        assert_eq!(
            ids_and_scores(&hits),
            [(3, 2), (1, 1), (2, 1)],
            "document 3 has two words starting with `gener`, so it ranks first"
        );
    }

    #[test]
    fn search_ignores_case() {
        let hits = sample().search("PYTHON", Match::Exact);
        assert_eq!(ids_and_scores(&hits), [(2, 1)]);
    }

    #[test]
    fn len_counts_documents_not_words() {
        let index = sample();
        assert_eq!(index.len(), 3);
        assert!(!index.is_empty());
        assert!(Index::new().is_empty());
    }

    #[test]
    fn callers_can_describe_every_match_mode() {
        assert_eq!(describe(Match::Exact), "whole words");
        assert_eq!(describe(Match::Prefix), "word starts");
    }
lints: [clippy::exhaustive_structs, clippy::exhaustive_enums]
forbid:
  - pattern: 'pub\s+(?:postings|documents)\s*:'
    message: "Index has invariants (each id once per word, a count that matches what was added): keep its fields private, so 1.x can change how it stores them."
hints:
  - "Which of the three types do callers read field by field, and which do they only use through methods? The test file answers it."
  - "`#[non_exhaustive]` on `Hit` keeps `hit.id` readable from other crates and makes new fields a minor change. Inside this crate, `Hit { id, score }` still compiles."
  - "The same attribute on `Match` makes new variants minor. The test's `_` arm already allows for it."
  - "`Index` needs no attribute once its fields are private: nobody outside can build or destructure it."
time_limit_ms: 3000
```

## Try it locally

Neither tool below can run in the exercise sandbox, which compiles one crate. On your machine, install cargo-semver-checks (`cargo install cargo-semver-checks --locked`; version 0.52.0 here), then make two copies of a crate called `throttle`: `v1` with `version = "1.0.0"` and this `src/lib.rs`, and `v2` with `version = "1.1.0"` and the draft from the semver section above.

```rust
//! throttle 1.0.0
use std::collections::HashMap;

pub struct Limits {
    pub per_second: u32,
    pub burst: u32,
}

pub enum Decision {
    Allow,
    Deny,
}

pub trait Store {
    fn get(&self, key: &str) -> Option<u32>;
    fn set(&mut self, key: &str, count: u32);
}

pub struct Limiter<S> {
    store: S,
    limits: Limits,
    denied: Vec<String>,
}

impl<S: Store> Limiter<S> {
    pub fn new(store: S, limits: Limits) -> Self {
        Limiter {
            store,
            limits,
            denied: Vec::new(),
        }
    }

    pub fn hit<K: AsRef<str>>(&mut self, key: K) -> Decision {
        let key = key.as_ref();
        let n = self.store.get(key).unwrap_or(0) + 1;
        self.store.set(key, n);
        if n <= self.limits.burst {
            Decision::Allow
        } else {
            self.denied.push(key.to_string());
            Decision::Deny
        }
    }

    pub fn denied_keys(&self) -> impl Iterator<Item = String> + use<S> {
        self.denied.clone().into_iter()
    }
}

#[derive(Default)]
pub struct MemoryStore(HashMap<String, u32>);

impl Store for MemoryStore {
    fn get(&self, key: &str) -> Option<u32> {
        self.0.get(key).copied()
    }

    fn set(&mut self, key: &str, count: u32) {
        self.0.insert(key.to_string(), count);
    }
}
```

```bash
cd v2
cargo semver-checks --baseline-root ../v1
```

The summary, and the first of the five failures (the other four have the same shape; the full list is in the semver section above):

```text
    Checking throttle v1.0.0 -> v1.1.0 (minor change)
     Checked [   0.004s] 208 checks: 203 pass, 5 fail, 0 warn, 71 skip

--- failure auto_trait_impl_removed: auto trait no longer implemented ---

Description:
A public type has stopped implementing one or more auto traits. This can break downstream code that depends on the traits being implemented.
        ref: https://doc.rust-lang.org/reference/special-types-and-traits.html#auto-traits
       impl: https://github.com/obi1kenobi/cargo-semver-checks/tree/v0.52.0/src/lints/auto_trait_impl_removed.ron

Failed in:
  type Limiter is no longer Send, in v2/src/lib.rs:24
  type Limiter is no longer Sync, in v2/src/lib.rs:24

(four more failures trimmed)

     Summary semver requires new major version: 5 major and 0 minor checks failed
```

On a published crate, plain `cargo semver-checks` downloads the latest release from crates.io as the baseline. Then try the defences: a default body for `reset` and an `Arc` in place of the `Rc` each remove a failure, and `#[non_exhaustive]` on `Limits` and `Decision` removes two more, but only when it is in *both* versions, which is the point of adding it before 1.0. With all four applied, one failure was left here: `enum_discriminants_undefined_variant_fields`. A downstream `Decision::Deny as u8` compiles against a fieldless enum even when it is `#[non_exhaustive]`, and fails with E0605 ("non-primitive cast") once any variant has fields; I checked both builds. A unit variant `Throttle`, with the retry time behind a method, keeps the release minor. Notice also what still passes: the `Display` bound on `hit`, which breaks every user whose key type has no `Display`.

The non-additive feature needs four crates in a workspace. This script builds them:

```bash
cargo new --lib ids && cargo new --lib billing && cargo new --lib analytics && cargo new app
cat > Cargo.toml <<'EOF'
[workspace]
members = ["ids", "billing", "analytics", "app"]
resolver = "3"
EOF
printf '\n[features]\ncompact = []\n' >> ids/Cargo.toml
cat > ids/src/lib.rs <<'EOF'
#[cfg(not(feature = "compact"))]
pub type Id = u64;
#[cfg(feature = "compact")]
pub type Id = u32;

pub fn parse(s: &str) -> Option<Id> {
    s.parse().ok()
}
EOF
echo 'ids = { path = "../ids" }' >> billing/Cargo.toml
cat > billing/src/lib.rs <<'EOF'
/// Invoice numbers are stored as BIGINT.
pub fn invoice_number(raw: &str) -> Option<u64> {
    let id: u64 = ids::parse(raw)?;
    Some(id)
}
EOF
echo 'ids = { path = "../ids", features = ["compact"] }' >> analytics/Cargo.toml
cat > analytics/src/lib.rs <<'EOF'
pub fn bucket(raw: &str) -> Option<u32> {
    ids::parse(raw).map(|id| id % 16)
}
EOF
printf 'billing = { path = "../billing" }\nanalytics = { path = "../analytics" }\n' >> app/Cargo.toml
cat > app/src/main.rs <<'EOF'
fn main() {
    println!("{:?} {:?}", billing::invoice_number("42"), analytics::bucket("42"));
}
EOF
cargo build -p billing   # succeeds
cargo build -p app       # fails in billing
cargo tree -e features -i ids -p app
```

`cargo build -p billing` succeeds; `cargo build -p app` fails in `billing` with the E0308 shown in the features section; and `cargo tree` shows who turned `compact` on (paths shortened):

```text
ids v0.1.0 (…/ids)
├── ids feature "compact"
│   └── analytics v0.1.0 (…/analytics)
│       └── analytics feature "default"
│           └── app v0.1.0 (…/app)
│               └── app feature "default" (command-line)
└── ids feature "default"
    ├── analytics v0.1.0 (…/analytics) (*)
    └── billing v0.1.0 (…/billing)
        └── billing feature "default"
            └── app v0.1.0 (…/app) (*)
```

## Senior signals

- You design a library's public surface as a short list of names re-exported at the root, over a private module tree whose paths can change in any release.
- You default to private, share inside the crate with `pub(crate)`, and keep `pub` for what you will support; `unreachable_pub` keeps the word honest.
- You can list what a downstream crate can rely on beyond `pub` items: field shapes, trait impls, auto traits leaking through private fields and `impl Trait`, bounds, features, MSRV.
- You know Cargo's compatibility rule (the left-most non-zero component), so you treat a `0.x` minor bump as a major one.
- You can name the surprising major changes from the Cargo Book's SemVer chapter and the defence for each, and you put `#[non_exhaustive]` on growing types before the first release because it cannot be added after.
- You run cargo-semver-checks in CI and know what it misses (bounds, `impl Trait` auto traits, feature-dependent changes), so you also keep auto-trait assertions and a downstream-style test.
- You keep features additive, gate integrations rather than core types, and re-export or hide every dependency type your API exposes.

## Check yourself

```quiz
- q: |-
    `Decision` is in your own crate. What happens when you build this crate?

    ```rust
    #[non_exhaustive]
    pub enum Decision {
        Allow,
        Deny,
    }

    pub fn status(d: Decision) -> u16 {
        match d {
            Decision::Allow => 200,
            Decision::Deny => 429,
        }
    }
    ```
  options: ["It compiles, with an `unreachable_patterns` warning on the match", "E0004: a `non_exhaustive` enum needs a wildcard arm everywhere", "E0004 here, and the fix is a wildcard arm that returns 500", "It compiles: inside its own crate the attribute has no effect"]
  answer: 3
  explanation: >-
    The Reference says non_exhaustive has no effect within the defining crate, so the crate's own matches stay exhaustive and the compiler still tells you which arms to add when a variant appears. Other crates must add a wildcard arm, which is what makes a new variant a minor change. A wildcard arm here would hide that help, which is why the attribute does not require one.
- q: >-
    Your crate is at 2.3.0, and every public struct has at least one private field unless noted. Which change in the next release needs 3.0.0 under the Cargo Book's SemVer rules?
  options: ["Adding `pub timeout: Duration` to `Options`, whose fields are all public", "Adding a `pub fn shrink(&mut self)` method to `Pool`", "Loosening `fn spawn<F: Fn() + Send + Sync>` to `F: Fn() + Send`", "Adding a private `created_at` field to `Pool`"]
  answer: 0
  explanation: >-
    "Adding a public field when no private field exists" is major: every downstream struct literal for Options stops compiling with E0063. #[non_exhaustive] on Options from its first release, plus a constructor or Default, would have made it minor. Adding a private field to a struct that already has one is minor, loosening a bound is minor, and adding an inherent method is minor (possibly-breaking only if it collides with a trait method of the same name).
- q: |-
    What happens when you build this crate?

    ```rust fails
    mod clock {
        pub(crate) fn millis_between(earlier: u64, later: u64) -> u64 {
            later.saturating_sub(earlier)
        }
    }

    pub use clock::millis_between;
    ```
  options: ["It compiles, but `unreachable_pub` warns about the re-export", "It compiles, and the re-export stays `pub(crate)` like the item", "It compiles, and the function becomes part of the public API", "E0364: an item public only within the crate cannot be re-exported"]
  answer: 3
  explanation: >-
    A re-export cannot make an item more visible than the item itself declares. rustc reports E0364 ("only public within the crate, and cannot be re-exported outside") and suggests marking the item pub. That is the useful redundancy of a facade: every exported name is declared public both where it is defined and where it is re-exported, so neither line can widen the API by accident.
- q: >-
    An application's Cargo.toml says `rand = "0.8.5"`. rand 0.8.9 and 0.9.0 are both on crates.io. What does `cargo update -p rand` give it?
  options: ["0.8.9: `0.8.5` means `>=0.8.5, <0.9.0` in Cargo", "0.9.0, because `0.8.5` means at least 0.8.5", "0.9.0 only if the lockfile is deleted first", "0.8.5: a version without operators is an exact pin"]
  answer: 0
  explanation: >-
    Cargo's default requirements treat versions as compatible when their left-most non-zero component matches, so for a 0.x crate the minor number acts as the major: 0.8.5 means >=0.8.5, <0.9.0. That differs from the SemVer specification, which promises nothing before 1.0. An exact pin is written =0.8.5, and moving to 0.9 is an edit to Cargo.toml, not an update.
- q: >-
    A 1.x library has a public `struct Session { id: u64, cache: Vec<u8> }` with private fields. A pull request changes `cache` to `Rc<RefCell<Vec<u8>>>` to share it with a background helper, and asks for a patch release. What does a reviewer say?
  options: ["Major: `Session` stops being `Send` and `Sync`", "Major: changing any field's type is listed as breaking", "Fine, because `Rc` and `RefCell` are standard library types", "Fine: private fields are not part of the public API"]
  answer: 0
  explanation: >-
    Auto traits are implemented when every field implements them, so a private field decides a public property. Downstream code that moves a Session into a spawned task or shares it across threads stops compiling. cargo-semver-checks reports it as auto_trait_impl_removed. Changing a private field's type is otherwise invisible, which is why the reviewer's question is about Send and Sync, not about the field.
- q: >-
    A library adds a feature `small` that changes the return type of `pub fn index()` from `Vec<Entry>` to `SmallVec<[Entry; 8]>`. A user who never enables the feature reports a build failure in their own crate. Why?
  options: ["Features are on by default unless `default-features = false`", "The feature changed the lockfile, which pins the new type", "Another crate in their graph enabled it, and features unify", "Cargo enables every feature when building documentation"]
  answer: 2
  explanation: >-
    Cargo builds one copy of the library with the union of all features its dependents request, so any crate in the graph that enables small changes index()'s return type for everyone, including code written against the default. That is why features must be additive: a feature may add a function, such as index_fast(), never change an existing signature. New features are not default unless the author puts them in `default`.
```
