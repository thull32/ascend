---
slug: macros-and-when-not-to
title: "Macros, and when not to write one"
description: "Read the macros you consume every day the way the compiler sees them, write a small macro_rules! properly (fragments, repetition, hygiene, $crate, exporting), see what derive and attribute macros generate with cargo expand, measure what macros cost in build time and code size, and apply the order a reviewer uses before accepting one: a function, a generic, a trait, then a macro."
minutes: 50
difficulty: medium
tags: [rust, macros, macro-rules, derive, proc-macros, api-design, languages]
---
Python changes programs while they run. A decorator is a function that takes a function and returns another one, applied when the `def` executes; a metaclass rewrites a class as it is created. This retry decorator is in thousands of codebases:

```python
import functools


def retry(attempts):
    def wrap(fn):
        @functools.wraps(fn)
        def run(*args, **kwargs):
            for attempt in range(1, attempts + 1):
                try:
                    return fn(*args, **kwargs)
                except IOError as e:
                    if attempt == attempts:
                        raise
                    print(f"attempt {attempt} failed: {e}")
        return run
    return wrap


@retry(3)
def load(path):
    ...
```

Rust has no decorators. It has macros, which look similar from a distance (`#[tokio::main]` sits where a decorator would) and work in a completely different way: they run inside the compiler, before type checking, and turn tokens into more tokens. An engineer who wants `@retry(3)` in their first month of Rust often writes this:

```rust
/// Evaluates `$body` (a `Result`) up to `$attempts` times, logging failures.
macro_rules! retry {
    ($attempts:expr, $body:expr) => {{
        let mut attempt = 0;
        loop {
            attempt += 1;
            match $body {
                Ok(value) => break Ok(value),
                Err(e) if attempt < $attempts => eprintln!("attempt {attempt} failed: {e}"),
                Err(e) => break Err(e),
            }
        }
    }};
}

/// Fails twice with a timeout, then returns "42".
fn flaky_read(calls: &mut u32) -> Result<String, String> {
    *calls += 1;
    if *calls < 3 {
        Err(format!("timeout #{calls}"))
    } else {
        Ok("42".to_string())
    }
}

fn load(calls: &mut u32) -> Result<u32, String> {
    retry!(3, {
        let raw = flaky_read(calls)?;
        raw.parse::<u32>().map_err(|e| e.to_string())
    })
}

fn main() {
    let mut calls = 0;
    let loaded = load(&mut calls);
    println!("{loaded:?} after {calls} call(s)");
}
```

```text
Err("timeout #1") after 1 call(s)
```

It compiles, clippy is silent, and it does not retry. The macro pastes `$body` into `load`, so the `?` inside it is a `?` in `load`: the first timeout returns from `load` before the loop ever sees an `Err`. Nothing at the call site says so. A reviewer leaves three comments.

1. **This is a function.** Everything the macro does can be written as `fn retry(attempts, op: impl FnMut() -> Result<T, E>)`, which the [closures lesson](/learn/rust/traits-and-api-design/closures-and-function-traits) built. A closure body is its own function, so `?` inside it returns from the closure, and the retry happens.
2. **Hidden control flow.** `?`, `return`, `break` and `continue` in a macro argument act on whatever the expansion puts around them. A reader cannot tell without opening the macro, and neither can the type checker, which never sees the macro, only its output.
3. **No signature.** `$attempts:expr` accepts any expression; the error for a wrong type will point inside the expansion. Rust-analyzer can complete inside a function call far better than inside a macro invocation, and rustdoc documents a function's types but only a macro's syntax.

## The idiom: a function first

```rust
/// Calls `op` up to `attempts` times, logging failures.
pub fn retry<T, E: Display>(attempts: u32, mut op: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        match op() {
            Ok(value) => return Ok(value),
            Err(e) if attempt < attempts => eprintln!("attempt {attempt} failed: {e}"),
            Err(e) => return Err(e),
        }
    }
}
```

```rust
fn load(calls: &mut u32) -> Result<u32, String> {
    retry(3, || {
        let raw = flaky_read(calls)?; // returns from the closure: retried
        raw.parse::<u32>().map_err(|e| e.to_string())
    })
}
```

```text
attempt 1 failed: timeout #1
attempt 2 failed: timeout #2
Ok(42) after 3 call(s)
```

The function is checked once, where it is defined, against its signature; every caller gets an error message about *its* argument, an IDE that knows the types, and documentation with the bounds spelled out. That is the general argument against a macro: a function is a contract the compiler checks, and a macro is a template it checks only after pasting.

Macros still exist for good reasons, and every Rust program uses dozens. They do things functions cannot: take a variable number of arguments (`println!`), accept syntax that is not an expression (`matches!(x, Some(1..=9))`), see their arguments as source text (`assert_eq!` prints both values; `dbg!` prints the expression itself), generate items such as trait impls, and run code at compile time over a type's definition (`#[derive]`). The rest of this lesson is about telling those cases apart, from the consumer's side first.

## Three kinds of macro, and what each runs on

| Kind | Looks like | Defined by | Runs on | Examples you use |
|---|---|---|---|---|
| Declarative | `name!(…)` | `macro_rules!`, in any crate | Pattern-matching over token trees | `vec!`, `println!`, `matches!`, `assert_eq!`, `tokio::select!` |
| Derive | `#[derive(Name)]` on a type | A `proc-macro` crate | The type's tokens; adds items after it | `Debug`, `Serialize`, `thiserror::Error` |
| Attribute | `#[name]` on an item | A `proc-macro` crate | The item's tokens; replaces the item | `#[tokio::main]`, `#[tracing::instrument]` |
| Function-like (procedural) | `name!(…)` | A `proc-macro` crate | Arbitrary Rust code over the tokens | `sqlx::query!` |

Declarative macros are interpreted by the compiler: a list of rules, each a pattern and a template. Procedural macros are compiled Rust programs, built for the host as a separate crate with `proc-macro = true`, which the compiler loads and calls with a stream of tokens; nearly all of them parse those tokens with `syn` and build the output with `quote`. That separate-crate requirement is why this course's exercises cannot include a procedural macro: the sandbox compiles one crate, and this repository's builder deliberately gives learners' code no build scripts or proc-macro crates of their own.

## Writing a `macro_rules!` properly

The legitimate home of `macro_rules!` is repetition the type system cannot express. The standard library's own implementations of numeric traits are written this way, and here is the same move in a metrics library. A gauge accepts any number and records it as an `f64`. Generics first:

```rust fails
/// A value a metrics library can record as a gauge.
pub trait Gauge {
    fn to_f64(self) -> f64;
}

// Generics first: one blanket impl for every type that converts to f64.
impl<T: Into<f64>> Gauge for T {
    fn to_f64(self) -> f64 {
        self.into()
    }
}

pub fn record(name: &str, value: impl Gauge) -> String {
    format!("{name}={}", value.to_f64())
}

fn main() {
    println!("{}", record("temperature", -3_i8));
    println!("{}", record("queue_depth", 42_u64));
}
```

```text
error[E0277]: the trait bound `f64: From<u64>` is not satisfied
  --> examples/gauge_generic.rs:19:42
   |
19 |     println!("{}", record("queue_depth", 42_u64));
   |                    ------                ^^^^^^ the trait `From<u64>` is not implemented for `f64`
   |                    |
   |                    required by a bound introduced by this call
   |
   = help: `f64` implements trait `From<T>`:
             From<bool>
             From<f16>
             From<f32>
             From<i16>
             From<i32>
             From<i8>
             From<u16>
             From<u32>
             From<u8>
(the notes pointing at the blanket impl and at `record` trimmed)
```

The standard library implements `From` only for lossless conversions, and a `u64` does not fit in an `f64`'s 52-bit mantissa. Adding `impl Gauge for u64` beside the blanket impl is rejected too (E0119, "upstream crates may add a new impl of trait `std::convert::Into<f64>` for type `u64` in future versions"). The operation the gauge needs, `as f64`, is not a trait method, so no bound can ask for it. That is the condition under which a macro is the right tool:

```rust
/// A value a metrics library can record as a gauge.
pub trait Gauge {
    fn to_f64(self) -> f64;
}

/// Implements `Gauge` for each listed numeric type with an `as` cast, which
/// no trait expresses (`From<u64>` for `f64` does not exist: it can lose
/// precision above 2^53, which a gauge accepts).
macro_rules! impl_gauge {
    ($($t:ty),+ $(,)?) => {
        $(
            impl Gauge for $t {
                fn to_f64(self) -> f64 {
                    self as f64
                }
            }
        )+
    };
}

impl_gauge!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize, f32);

impl Gauge for f64 {
    fn to_f64(self) -> f64 {
        self
    }
}

pub fn record(name: &str, value: impl Gauge) -> String {
    format!("{name}={}", value.to_f64())
}

fn main() {
    println!("{}", record("queue_depth", 42_u64));
    println!("{}", record("temperature", -3_i8));
    println!("{}", record("ratio", 0.25_f32));
}
```

```text
queue_depth=42
temperature=-3
ratio=0.25
```

Read the rule as the compiler does. **The matcher** `($($t:ty),+ $(,)?)` says: one or more (`+`) fragments of kind `ty`, separated by commas, then an optional (`?`) trailing comma. **The transcriber** repeats its `$( … )+` block once per `$t` captured. Trace `impl_gauge!(u8, u16, u32)`: the matcher binds `$t` to `u8`, `u16`, `u32` in turn; the transcriber emits three `impl` blocks with `$t` replaced; the compiler then parses and type-checks those three impls as if you had typed them. `cargo expand` shows exactly that (the first two of eleven):

```text
impl Gauge for u8 {
    fn to_f64(self) -> f64 {
        self as f64
    }
}
impl Gauge for u16 {
    fn to_f64(self) -> f64 {
        self as f64
    }
}
```

**Fragment specifiers** decide what a `$name` matches and how it behaves afterwards. The Reference ("Macros By Example", "Metavariables") lists them: `block`, `expr`, `expr_2021`, `ident`, `item`, `lifetime`, `literal`, `meta`, `pat`, `pat_param`, `path`, `stmt`, `tt`, `ty`, `vis`. Pick the most specific one: `$t:ty` gives better errors than `$t:tt`, and a captured `expr` is pasted as one unit, so `$x * 2` with `$x` bound to `a + b` means `(a + b) * 2`. In edition 2024, `expr` also matches `const { … }` blocks and `_`, which it did not before; `expr_2021` keeps the old behaviour for macros that relied on it.

**Hygiene, honestly.** `macro_rules!` has *mixed-site* hygiene, in the Reference's words: local variables and labels are looked up where the macro is defined, everything else where it is called. So a `let` inside a macro cannot capture or shadow the caller's variable of the same name, which is the guarantee that matters most:

```rust
mod testing {
    /// Builds a `HashMap` of order ids to totals, for tests.
    #[macro_export]
    macro_rules! orders {
        ($($id:expr => $cents:expr),* $(,)?) => {{
            let mut map = ::std::collections::HashMap::new();
            $(map.insert($id, $cents);)*
            map
        }};
    }
}

fn main() {
    let map = [250, 1_200]; // the caller's own `map`
    let totals = crate::orders! { 1 => map[0], 2 => map[1] };
    let mut rows: Vec<_> = totals.into_iter().collect();
    rows.sort();
    println!("{rows:?}");
}
```

```text
[(1, 250), (2, 1200)]
```

The `map` in `map[0]` is the caller's array and the `map` inside the macro is its own `HashMap`; neither sees the other. But paths, types and functions are *not* hygienic: they resolve at the call site. The first draft of this macro wrote `HashMap::new()`, and a test file that had not imported `HashMap` failed with "error[E0433]: cannot find type `HashMap` in this scope", reported at the `orders!` call with the note "this error originates in the macro `orders`". The fix is what the standard library does: write absolute paths (`::std::collections::HashMap`), and for items from your own crate, start the path with `$crate`, which always means "the crate that defined this macro", whatever the caller has imported or renamed.

**Exporting.** A `macro_rules!` is in scope textually: after its definition, in the same module and its children. `#[macro_export]` makes it public, and puts it at the **crate root**, not in the module that defines it. Importing it from the module where it is written fails:

```text
error[E0432]: unresolved import `l6::testing::orders`
 --> examples/use_orders.rs:1:5
  |
1 | use l6::testing::orders;
  |     ^^^^^^^^^^^^^------
  |                  |
  |                  no `orders` in `testing`
  |
  = note: this could be because a macro annotated with `#[macro_export]` will be exported at the root of the crate instead of the module where it is defined
help: a macro with this name exists at the root of the crate
```

That is also why the `main` above calls `crate::orders!`. Everything an exported macro expands to must be reachable from the caller's crate, so libraries put the helpers their macros call in a `#[doc(hidden)] pub mod __private` (the [modules and semver lesson](/learn/rust/traits-and-api-design/modules-visibility-and-semver) covers why that module is outside the semver promise). The API Guidelines have a section of their own on macros: C-EVOCATIVE (input syntax looks like the output), C-MACRO-ATTR (attributes pass through), C-ANYWHERE (item macros work wherever items do), C-MACRO-VIS (they accept a visibility, which the `vis` fragment, stable since Rust 1.30, makes possible), and C-MACRO-TY (type fragments accept any type).

### The standard library's macros are the models

`matches!` is the shortest useful macro in `core` (Rust 1.98.1, `core/src/macros/mod.rs`, attributes trimmed):

```text
macro_rules! matches {
    ($expression:expr, $pattern:pat $(if $guard:expr)? $(,)?) => {
        match $expression {
            $pattern $(if $guard)? => true,
            _ => false
        }
    };
}
```

It exists because a pattern is not a value and cannot be passed to a function; the macro accepts one (`pat`) and builds the only construct that consumes it, a `match`. `vec!` has three rules for its three syntaxes (`vec![]`, `vec![x; n]`, `vec![a, b, c]`) and writes every path as `$crate::vec::…`. `dbg!` (`std/src/macros.rs`) shows the discipline that separates a careful macro from a dangerous one:

```text
    ($val:expr $(,)?) => {
        // Use of `match` here is intentional because it affects the lifetimes
        // of temporaries - https://stackoverflow.com/a/48732525/1063961
        match $val {
            tmp => {
                $crate::eprintln!("[{}:{}:{}] {} = {:#?}",
                    $crate::file!(),
                    $crate::line!(),
                    $crate::column!(),
                    $crate::stringify!($val),
                    // The `&T: Debug` check happens here (not in the format literal desugaring)
                    // to avoid format literal related messages and suggestions.
                    &&tmp as &dyn $crate::fmt::Debug,
                );
                tmp
            }
        }
    };
```

(the rule for zero arguments and the recursive rule for several trimmed). `$val` appears twice in the template, but it is *evaluated* once: the `match` binds its value to `tmp`, and the second mention is inside `stringify!`, which turns the tokens into a string without running them. A macro that pastes an expression twice evaluates it twice, with every side effect twice; a function cannot make that mistake. Every path starts with `$crate`, even `eprintln!`, so the macro works in a crate that has its own `eprintln`. `assert_eq!` follows the same pattern (it binds both sides in a `match` before comparing them).

## Derive macros: generated impls you should be able to read

`#[derive(Debug, Clone, PartialEq)]` on `struct Port { number: u16, name: String }` expands to this (`cargo expand`, cargo-expand 1.0.130, the `PartialEq` impl trimmed to its method):

```text
#[automatically_derived]
impl ::core::fmt::Debug for Port {
    #[inline]
    fn fmt(&self, f: &mut ::core::fmt::Formatter) -> ::core::fmt::Result {
        ::core::fmt::Formatter::debug_struct_field2_finish(
            f,
            "Port",
            "number",
            &self.number,
            "name",
            &&self.name,
        )
    }
}
#[automatically_derived]
impl ::core::clone::Clone for Port {
    #[inline]
    fn clone(&self) -> Port {
        Port {
            number: ::core::clone::Clone::clone(&self.number),
            name: ::core::clone::Clone::clone(&self.name),
        }
    }
}
    fn eq(&self, other: &Port) -> bool {
        self.number == other.number && self.name == other.name
    }
```

There is nothing in it you could not write, which is the point: a derive is a contract that the generated impl is the obvious one, field by field. The [standard traits lesson](/learn/rust/traits-and-api-design/the-standard-traits) covers when the obvious impl is wrong. This app's `AppError` ([Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) reads it) is a `#[derive(Debug, thiserror::Error)]` enum: every `Display` arm and `From` conversion it relies on is generated. Third-party derives work the same way, with more output: `#[derive(serde::Serialize, serde::Deserialize)]` on the same two-field struct expanded a 13-line program to 278 lines (serde 1.0.230), and the [thiserror lesson](/learn/rust/errors-and-types/library-errors-with-thiserror) read thiserror's expansion line by line.

Two habits make derives manageable. **Read the derive's documentation for its attributes**, which are its real API: `#[serde(rename_all = "camelCase")]`, `#[error("…")]` and `#[from]`; the [serde lesson](/learn/rust/services-in-rust/serde-in-depth) covers serde's. **Read its errors as errors in generated code.** When a field's type does not implement what the derive needs, the error points at the derive and names the field:

```rust fails
use std::time::Instant;

#[derive(serde::Serialize)]
pub struct Session {
    pub user: String,
    pub started: Instant,
}
```

```text
error[E0277]: the trait bound `Instant: serde::Serialize` is not satisfied
    --> src/main.rs:3:10
     |
   3 | #[derive(serde::Serialize)]
     |          ^^^^^^^^^^^^^^^^ the trait `Serialize` is not implemented for `Instant`
...
   6 |     pub started: Instant,
     |     --- required by a bound introduced by this call
     |
     = note: for local types consider adding `#[derive(serde::Serialize)]` to your `Instant` type
     = note: for types from other crates check whether the crate offers a `serde` feature flag
(the list of types that do implement `Serialize`, and the note pointing into serde_core, trimmed)
     = note: this error originates in the derive macro `serde::Serialize` (in Nightly builds, run with -Z macro-backtrace for more info)
```

The span on `#[derive(serde::Serialize)]` is where the generated code was "written"; the second span is the field whose type is wrong; the last note says the code came from a macro. The fix is always in your types or attributes (here, store a `SystemTime`, or skip the field with `#[serde(skip)]`), never in the expansion. When an error makes no sense at all, `cargo expand` and read the generated code.

## Attribute macros: your function, rewritten

An attribute macro receives the item it is attached to and returns a replacement. `#[tokio::main]` on `async fn main` produces this (tokio 1.54.2; the `async` body and a type check on it trimmed):

```text
fn main() {
    let body = async {
        // … the original body of `async fn main` …
    };
    #[allow(
        clippy::expect_used,
        clippy::diverging_sub_expression,
        clippy::needless_return,
        clippy::unwrap_in_result
    )]
    {
        use tokio::runtime::Builder;
        return Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("Failed building the Runtime")
            .block_on(body);
    }
}
```

Your `main` became a plain `fn main` that builds a multi-threaded runtime with every driver enabled and blocks on your body as a future. Knowing that answers several questions people ask the hard way: why `#[tokio::main(flavor = "current_thread")]` changes behaviour (it changes the `Builder` call), why you cannot call `block_on` again inside it (you are already inside one), and where the runtime's configuration lives if you need more control (write those four lines yourself). The `#[allow(...)]` attribute is the macro silencing lints on code you did not write, which is a macro author's responsibility.

`#[tracing::instrument]` on a five-line `fn charge(order_id: u64, cents: u64) -> bool` expanded to 114 lines (tracing 0.1.44): the function now creates a span named `charge` with `order_id` and `cents` recorded as fields, enters it, and runs your body inside, with extra branches for when the span is disabled. Function-like procedural macros go furthest: `sqlx::query!("SELECT …", id)` connects to the database *at compile time*, checks the SQL against the live schema and generates a typed struct for the row, which is why the services module's [database lesson](/learn/rust/services-in-rust/databases-with-sqlx-and-seaorm) needs a database to build it. In each case, the attribute's documentation is the contract and `cargo expand` is the proof.

## What macros cost

**Build time.** Every procedural macro depends on the `proc-macro2`, `quote` and `syn` chain, which must be compiled before anything that uses it. The thiserror lesson measured a tiny crate at 0.09 s with hand-written impls and 1.8 s with thiserror, nearly all of it that chain; the [workspaces lesson](/learn/rust/tooling-and-production/cargo-workspaces-and-features)'s build timeline shows `syn` holding the critical path of a typical service for the first third of its build. That cost is paid once per clean build and is shared by every derive. The cost that recurs is expansion: derives run again every time their crate recompiles. Measured here with three crates of 100 four-field structs each, differing only in their derives, rebuilt after touching the source (Rust 1.98.1, serde 1.0.230, `-j 4`, Ryzen 9 9950X3D under WSL2, three rounds, dependencies already built):

| Derives on each struct | Source lines | Lines after expansion | `cargo check` | `cargo build` |
|---|---|---|---|---|
| None | 699 | 604 | 0.04 s | 0.04 s |
| `Debug, Clone, PartialEq` | 799 | 4,604 | 0.06 s | 0.07 s |
| The same plus `Serialize, Deserialize` | 799 | 39,304 | 0.27 to 0.30 s | 0.31 to 0.33 s |

Serde's derives generated about 350 lines per struct and added about a quarter of a second to every check of this crate: small for one crate, noticeable in a 2,000-type domain model edited all day, and one reason large codebases move their serialised types into a crate of their own.

**Error messages and tooling.** Errors in generated code point at the macro call; a proc macro that panics reports the panic message at the attribute. Rust-analyzer expands macros to offer completion, but inside a macro's arguments it often can do less than inside a function call, and "go to definition" on a generated method lands on the derive.

**Hidden control flow and evaluation.** The opening `retry!` showed `?` escaping a macro; `dbg!` showed the care needed to evaluate an argument once.

**Review surface.** A macro is code that writes code, so a reviewer must check both the template and every expansion. Lints see the expansion: with clippy's `pedantic` group, the eleven-type `impl_gauge!` above produced eleven cast warnings (`cast_lossless` and `cast_precision_loss`), one per type, all pointing at the single `self as f64` line of the template.

## The order a reviewer applies before a macro is written

1. **A function.** Most "I need a macro" moments are a function with a closure parameter, as `retry` was.
2. **A generic function**, when the function must work for several types that share a trait.
3. **A trait with a blanket impl**, when the behaviour must attach to many types (`impl<T: Display> Describe for T`).
4. **`macro_rules!`**, when what varies cannot be expressed as a type or a trait bound: implementing a trait for a list of types through operations no trait names (`as` casts, `to_be_bytes`, which are inherent methods of each integer type), a table of test cases with names, a small syntax that reads better than nested constructors in test data. Keep it in the module that needs it, use the most specific fragments, absolute paths and `$crate`, and evaluate each argument once.
5. **A procedural macro**, only when the input is a type definition or a syntax no `macro_rules!` can parse, and the payoff is used across many crates. It lives in its own `proc-macro` crate with its own tests, including compile-fail tests that check its error messages (the usual tool is David Tolnay's `trybuild` crate), and it adds the `syn` build cost to every user.

Writing procedural macros is outside this course's exercises, because the sandbox cannot build a `proc-macro` crate. The two resources maintainers point people to are *The Little Book of Rust Macros* (maintained by Lukas Wirth, the most complete guide to `macro_rules!`, with procedural macros still a work in progress) and David Tolnay's proc-macro-workshop on GitHub, five projects from `derive(Builder)` to `#[bitfield]` with tests that grade each step. The Rust Reference's "Procedural Macros" chapter is the specification.

## What the community settled on, and where it still argues

Settled: consume the standard macros and the well-known derives freely; prefer a function, then generics, then a trait; `macro_rules!` for repetition the type system cannot express; `$crate` and absolute paths in exported macros; procedural macros in their own crate.

The split is about writing them. One camp sees macros as how Rust removes boilerplate: serde, thiserror, clap's derive and tokio's attributes made whole categories of code disappear, and a codebase that refuses macros writes hundreds of trait impls by hand and gets one wrong. The other camp has maintained codebases where a clever internal macro language grew until only its author could change it: every error points into an expansion, rust-analyzer cannot help, and new engineers learn a dialect before they can fix a bug. Both are describing real code.

This course's position: **the boilerplate argument is right for widely used derives and wrong for most internal macros.** A derive used by the whole ecosystem has documentation, thousands of users who found its edge cases, and an expansion that is the obvious code; its cost is build time, which is measured above and usually worth it. An internal macro has one author, no documentation of its edge cases, and a reviewer who must read the template and imagine its expansions. So an internal `macro_rules!` has to justify itself the way `impl_gauge!` does: something a generic cannot express, a list that would otherwise be copied, an expansion you can show with `cargo expand` in the pull request. A team rule that works: any new macro's pull request includes the expansion of one real call.

## When to break the rule

- **A list of types that will grow.** Six hand-written impls are readable; twelve that differ in one token are where a copy-paste error hides (a `WIDTH` of 4 on an `i64`). Switch to a macro, deriving per-type facts from the type itself (`size_of::<$t>()`), when the copies stop being worth reading.
- **Test tables.** A macro that generates one named `#[test]` per case gives a failure report per case, which a loop over a table cannot.
- **Compile-time inputs.** `include_str!`, `include_bytes!`, `env!` and `concat!` read files, the build environment and literals while compiling, which no function can; use the standard ones rather than writing your own.
- **Variadic syntax at an API's edge**, as `json!` in serde_json does for literal JSON. Keep the macro thin over functions that do the work.

## How it fails in production

**Symptom: a retried operation fails on the first transient error; logs show no retry attempts.** Diagnosis: a retry (or timeout, or transaction) helper written as a macro whose body contains `?` or `return`, which acts on the enclosing function, as in the opening example. Fix: a function taking a closure; until then, grep for the macro's call sites with `?` inside them.

**Symptom: a metric or counter reads half what it should, or a side effect happens twice.** Diagnosis: a macro that pastes an argument twice (`if $x > max { max } else { $x }`), called with an expression that has a side effect, such as a counter that resets when read. The first evaluation consumes the value and the second sees what is left. Fix: bind each argument once (`match $x { v => … }`, as `dbg!` does), or better, make it a function; the second exercise below is this bug.

**Symptom: a clean build in CI takes minutes longer after "just adding a derive", or an edit to one model file rebuilds slowly.** Diagnosis: the first procedural macro in a crate that had none (the `syn` chain), or thousands of derives in one crate re-expanding on every change; `cargo build --timings` shows both. Fix: accept the first if the derive earns it; for the second, move the derived types into their own crate so edits elsewhere do not re-expand them, and drop derives nobody calls.

## What a reviewer flags

- **A macro that could be a function**, especially one wrapping a block of code. Ask for the function and a closure.
- **An expression argument pasted more than once** in the template. Bind it once.
- **Relative paths in an exported macro** (`HashMap::new()`, `helper()`). Use `::std::…` and `$crate::…`.
- **`tt` where `expr`, `ty` or `ident` would do.** Specific fragments give specific errors.
- **A macro whose call contains `?`, `return` or `break`.** Check what the expansion wraps around them.
- **A new procedural macro crate** for something a derive in a well-known crate or a `macro_rules!` already does.
- **A derive added to a type "in case"** (`Serialize` on an internal type). Each one costs build time and becomes API.

## Exercises

```exercise
id: one-macro-for-six-impls
title: "Make it idiomatic: six copied impls, one macro"
prompt: |
  `Wire` encodes fixed-width integers big-endian for a binary protocol. Its six implementations
  were copied and edited by hand, and every test passes. The next protocol version adds four more
  types, and the reviewer does not want ten copies that differ in one token, nor a `WIDTH`
  constant typed by hand ten times.

  A generic impl cannot do it: `to_be_bytes` and `from_be_bytes` are inherent methods of each
  integer type, not methods of any trait. Replace the six impls with one `macro_rules!` that
  takes the list of types and writes each impl, and take each width from the type rather than a
  literal.

  Done when the tests still pass, clippy is quiet, and no trait impl is written out by hand for
  `u8`, `u16`, `u32`, `u64`, `i32` or `i64`.
languages: [rust]
starter:
  rust: |
    /// A fixed-width integer in a binary protocol, big-endian on the wire.
    pub trait Wire: Sized {
        /// How many bytes the value takes on the wire.
        const WIDTH: usize;

        /// Appends the value's bytes to `out`.
        fn put(&self, out: &mut Vec<u8>);

        /// Reads a value from the front of `bytes`, or `None` if there are too few.
        fn get(bytes: &[u8]) -> Option<Self>;
    }

    impl Wire for u8 {
        const WIDTH: usize = 1;

        fn put(&self, out: &mut Vec<u8>) {
            out.extend_from_slice(&self.to_be_bytes());
        }

        fn get(bytes: &[u8]) -> Option<Self> {
            let head = bytes.get(..Self::WIDTH)?;
            Some(u8::from_be_bytes(head.try_into().ok()?))
        }
    }

    impl Wire for u16 {
        const WIDTH: usize = 2;

        fn put(&self, out: &mut Vec<u8>) {
            out.extend_from_slice(&self.to_be_bytes());
        }

        fn get(bytes: &[u8]) -> Option<Self> {
            let head = bytes.get(..Self::WIDTH)?;
            Some(u16::from_be_bytes(head.try_into().ok()?))
        }
    }

    impl Wire for u32 {
        const WIDTH: usize = 4;

        fn put(&self, out: &mut Vec<u8>) {
            out.extend_from_slice(&self.to_be_bytes());
        }

        fn get(bytes: &[u8]) -> Option<Self> {
            let head = bytes.get(..Self::WIDTH)?;
            Some(u32::from_be_bytes(head.try_into().ok()?))
        }
    }

    impl Wire for u64 {
        const WIDTH: usize = 8;

        fn put(&self, out: &mut Vec<u8>) {
            out.extend_from_slice(&self.to_be_bytes());
        }

        fn get(bytes: &[u8]) -> Option<Self> {
            let head = bytes.get(..Self::WIDTH)?;
            Some(u64::from_be_bytes(head.try_into().ok()?))
        }
    }

    impl Wire for i32 {
        const WIDTH: usize = 4;

        fn put(&self, out: &mut Vec<u8>) {
            out.extend_from_slice(&self.to_be_bytes());
        }

        fn get(bytes: &[u8]) -> Option<Self> {
            let head = bytes.get(..Self::WIDTH)?;
            Some(i32::from_be_bytes(head.try_into().ok()?))
        }
    }

    impl Wire for i64 {
        const WIDTH: usize = 8;

        fn put(&self, out: &mut Vec<u8>) {
            out.extend_from_slice(&self.to_be_bytes());
        }

        fn get(bytes: &[u8]) -> Option<Self> {
            let head = bytes.get(..Self::WIDTH)?;
            Some(i64::from_be_bytes(head.try_into().ok()?))
        }
    }

    /// Encodes a header: a version byte, a 16-bit flags field and a 64-bit id.
    pub fn header(version: u8, flags: u16, id: u64) -> Vec<u8> {
        let mut out = Vec::new();
        version.put(&mut out);
        flags.put(&mut out);
        id.put(&mut out);
        out
    }
test_file:
  rust: |
    use exercise::*;

    fn round_trip<T: Wire + PartialEq + std::fmt::Debug>(value: T) {
        let mut out = Vec::new();
        value.put(&mut out);
        assert_eq!(
            out.len(),
            T::WIDTH,
            "{value:?} should take {} bytes",
            T::WIDTH
        );
        assert_eq!(T::get(&out), Some(value), "{out:?} should decode back");
    }

    #[test]
    fn every_type_round_trips() {
        round_trip(0xAB_u8);
        round_trip(0xABCD_u16);
        round_trip(0xDEAD_BEEF_u32);
        round_trip(u64::MAX - 1);
        round_trip(-42_i32);
        round_trip(i64::MIN);
    }

    #[test]
    fn widths_match_the_types() {
        assert_eq!(
            [
                u8::WIDTH,
                u16::WIDTH,
                u32::WIDTH,
                u64::WIDTH,
                i32::WIDTH,
                i64::WIDTH
            ],
            [1, 2, 4, 8, 4, 8]
        );
    }

    #[test]
    fn values_are_big_endian() {
        let mut out = Vec::new();
        0x0102_0304_u32.put(&mut out);
        assert_eq!(out, [1, 2, 3, 4], "the most significant byte comes first");
    }

    #[test]
    fn too_few_bytes_is_none() {
        assert_eq!(u32::get(&[1, 2, 3]), None);
        assert_eq!(i64::get(&[]), None);
    }

    #[test]
    fn get_reads_only_the_front() {
        assert_eq!(u16::get(&[0, 7, 9, 9]), Some(7));
    }

    #[test]
    fn encodes_a_header() {
        assert_eq!(
            header(2, 0x8001, 7),
            [2, 0x80, 0x01, 0, 0, 0, 0, 0, 0, 0, 7]
        );
    }
forbid:
  - pattern: 'impl\s+[\w:]+\s+for\s+(?:u8|u16|u32|u64|i32|i64)\b'
    message: "Write each impl once, in a `macro_rules!` that takes the list of types, instead of by hand per type."
  - pattern: 'WIDTH\s*:\s*usize\s*=\s*\d'
    message: "Take the width from the type (`size_of::<$t>()`), so it cannot disagree with it."
hints:
  - "Start from one impl and turn the type into a metavariable: `macro_rules! impl_wire { ($($t:ty),+ $(,)?) => { $( impl Wire for $t { ... } )+ }; }`."
  - "`size_of::<$t>()` is a `const fn` and is in the prelude, so `const WIDTH: usize = size_of::<$t>();` works inside the impl."
  - "In the template, call the associated function as `<$t>::from_be_bytes(...)`: a `ty` fragment needs the angle brackets to be used as a path."
time_limit_ms: 3000
```

```exercise
id: percent-is-a-function
title: "Fix it: the percentage that reads its counter twice"
prompt: |
  The end-of-window report says `errors 0%` even when requests failed. `report` passes
  `self.take_errors()`, which returns the error count *and resets it*, to a `percent!` macro, and
  the macro's template mentions `$part` twice.

  Do not patch the call site: the macro is the bug. Nothing in `percent!` needs a macro, so
  replace it with a function `percent` that works for both the `u64` and the `u32` counters (a
  generic function, or a function over `u64` that the `u32` counters convert into), and keep its
  behaviour: rounded down, capped at 100, and 0 when the whole is 0.

  Done when the tests pass, clippy is quiet, and the file has no `macro_rules!`.
languages: [rust]
starter:
  rust: |
    /// `part` as a percentage of `whole`, rounded down and capped at 100.
    /// A whole of zero gives 0.
    macro_rules! percent {
        ($part:expr, $whole:expr) => {
            if $whole == 0 {
                0
            } else if $part >= $whole {
                100
            } else {
                $part * 100 / $whole
            }
        };
    }

    /// Request counters for one reporting window.
    #[derive(Debug, Default)]
    pub struct Window {
        requests: u64,
        errors: u64,
        slow: u32,
        sampled: u32,
    }

    impl Window {
        pub fn record(&mut self, ok: bool, slow: bool) {
            self.requests += 1;
            self.sampled += 1;
            if !ok {
                self.errors += 1;
            }
            if slow {
                self.slow += 1;
            }
        }

        /// Returns the error count and starts counting again from zero.
        pub fn take_errors(&mut self) -> u64 {
            std::mem::take(&mut self.errors)
        }

        /// The report line sent at the end of each window. Resets the error count.
        pub fn report(&mut self) -> String {
            let errors = percent!(self.take_errors(), self.requests);
            let slow = percent!(self.slow, self.sampled);
            format!("errors {errors}%, slow {slow}%")
        }
    }
test_file:
  rust: |
    use exercise::*;

    fn window(outcomes: &[(bool, bool)]) -> Window {
        let mut w = Window::default();
        for &(ok, slow) in outcomes {
            w.record(ok, slow);
        }
        w
    }

    #[test]
    fn reports_the_error_rate() {
        let mut w = window(&[(false, false), (true, false), (true, false), (true, false)]);
        assert_eq!(w.report(), "errors 25%, slow 0%");
    }

    #[test]
    fn reports_the_slow_rate() {
        let mut w = window(&[(true, true), (true, true), (true, false)]);
        assert_eq!(
            w.report(),
            "errors 0%, slow 66%",
            "2 of 3 is 66% rounded down"
        );
    }

    #[test]
    fn an_empty_window_reports_zero() {
        assert_eq!(Window::default().report(), "errors 0%, slow 0%");
    }

    #[test]
    fn a_window_of_only_errors_reports_100() {
        let mut w = window(&[(false, true), (false, false)]);
        assert_eq!(w.report(), "errors 100%, slow 50%");
    }

    #[test]
    fn report_resets_the_error_count_once() {
        let mut w = window(&[(false, false), (true, false)]);
        assert_eq!(w.report(), "errors 50%, slow 0%");
        assert_eq!(
            w.take_errors(),
            0,
            "the report should already have taken the errors"
        );
    }
forbid:
  - pattern: '\bmacro_rules\s*!'
    message: "Nothing here needs a macro: a function evaluates each argument exactly once."
hints:
  - "Expand `percent!(self.take_errors(), self.requests)` in your head: how many times is `take_errors` called, and what does the second call return?"
  - "A function receives its arguments already evaluated, once each. `fn percent(part: u64, whole: u64) -> u64` plus `u64::from(self.slow)` is enough."
  - "For a generic version, the bounds are the operations the body uses: comparison (`PartialOrd`), `Mul` and `Div` with `Output = T`, `Copy`, and a way to make 0 and 100 (`From<u8>`)."
time_limit_ms: 3000
```

## Try it locally

`cargo expand` is a third-party subcommand that prints a crate after macro expansion, using the compiler's unstable `-Zunpretty=expanded` output; version 1.0.130 ran here on the stable 1.98.1 toolchain, with no nightly installed.

```bash
cargo install cargo-expand          # 1.0.130 here
cargo new --bin expandme && cd expandme
cargo add tokio --features full
cargo add serde --features derive
```

Put a derive and `#[tokio::main]` in `src/main.rs`, as in the derive section above, then:

```bash
cargo expand                  # the whole crate
cargo expand --lib some::module  # one module of a library
cargo expand --example gauge  # an example target
```

You should see the `Debug`, `Clone` and `PartialEq` impls shown earlier, and a `fn main` that builds a runtime. Try `#[tokio::main(flavor = "current_thread")]` and compare. To see what derives cost in your own crate, compare `cargo expand | wc -l` with `wc -l src/**/*.rs`, and run `cargo build --timings` from clean to find the proc-macro chain on the critical path.

## Senior signals

- You know what each kind of macro runs on (token patterns, a type definition, an item) and can predict what `#[derive(Debug)]`, `#[tokio::main]` and `#[tracing::instrument]` turn your code into, and check with `cargo expand`.
- You apply the order: function, generic function, trait with a blanket impl, `macro_rules!`, procedural macro; and you can name what a generic could not express before accepting a macro.
- You write a `macro_rules!` with specific fragments, repetition, absolute paths and `$crate`, evaluate each argument once, and know where `#[macro_export]` puts it.
- You can explain mixed-site hygiene in one sentence: locals and labels are hygienic, paths are not.
- You read derive errors as errors in generated code, fix them in your types or attributes, and know which derives your types carry and why.
- You can quote what macros cost here: hundreds of generated lines per serde-derived struct, re-expanded on every rebuild, and the `syn` chain on the clean-build critical path.
- You treat hidden control flow in macro arguments (`?`, `return`, `break`) as a review item.

## Check yourself

```quiz
- q: |-
    What does this program print?

    ```rust
    macro_rules! double_print {
        ($x:expr) => {
            println!("{} {}", $x, $x)
        };
    }

    fn main() {
        let mut ids = 1..;
        double_print!(ids.next().unwrap());
    }
    ```
  options: ["`1 2`, because the expression is pasted twice and runs twice", "`2 2`, because macros evaluate arguments lazily at the end", "`1 1`, because the argument is evaluated once and reused", "It fails to compile: `ids` is borrowed mutably twice"]
  answer: 0
  explanation: >-
    A macro pastes tokens, so the expansion contains ids.next().unwrap() twice and each runs, giving 1 then 2. A function would receive one evaluated value. The borrow checker sees two sequential calls, which is fine. This is why dbg! and assert_eq! bind their arguments with a match before using them, and why a macro whose template repeats an expression argument is a review comment.
- q: |-
    `use_orders.rs` is in another crate, and `orders!` is defined in `mylib/src/testing.rs` with `#[macro_export]`. Which import works?

    ```rust
    // mylib/src/testing.rs
    #[macro_export]
    macro_rules! orders {
        () => {
            ::std::collections::HashMap::<u64, u64>::new()
        };
    }
    ```
  options: ["Neither: `macro_rules!` macros cannot be imported with `use`", "`use mylib::macros::orders;`, the crate's macro namespace", "`use mylib::testing::orders;`, the module where it is defined", "`use mylib::orders;`, because the macro lives at the crate root"]
  answer: 3
  explanation: >-
    The Reference says #[macro_export] makes a macro available in the root of the crate for path-based resolution, whatever module it is written in. Importing it from testing fails with E0432 and the note that a macro annotated with #[macro_export] is exported at the root. Since Rust 1.30, macros from other crates are imported with use like any item.
- q: |-
    A teammate proposes this to remove repetition. What does a reviewer say first?

    ```rust
    macro_rules! with_timing {
        ($name:expr, $body:block) => {{
            let start = std::time::Instant::now();
            let result = $body;
            println!("{} took {:?}", $name, start.elapsed());
            result
        }};
    }
    ```
  options: ["`$name` should be an `ident`, so that it is checked at compile time", "It should be a procedural macro, so that it can be an attribute", "Fine: a block fragment is the idiomatic way to wrap code", "It should be a function taking a closure, e.g. `timed(name, || ...)`"]
  answer: 3
  explanation: >-
    Everything it does, a generic function with an FnOnce parameter can do, with a signature, IDE support and no hidden control flow: as written, a `?` or `return` inside $body acts on the caller's function and skips the timing line. The decision order is function, generic, trait, macro_rules!, and a procedural macro only when nothing else can express the input. Changing the fragment kind does not address any of that.
- q: >-
    A blanket `impl<T: Into<f64>> Gauge for T` does not cover `u64`. A colleague adds `impl Gauge for u64` beside it. What happens?
  options: ["E0277, because the blanket impl's bound is checked for `u64` first", "It compiles, and the specific impl takes priority for `u64`", "E0119: conflicting impls, as `u64: Into<f64>` may be added upstream", "It compiles, but calls on `u64` are ambiguous at run time"]
  answer: 2
  explanation: >-
    Coherence must hold for future versions of the standard library too, and core could one day implement From<u64> for f64, so rustc rejects the second impl with E0119 ("upstream crates may add a new impl of trait Into<f64> for type u64"). Stable Rust has no specialization. When the operation you need (an as cast) is not a trait method, one impl per type is the answer, and a macro_rules! over the list of types writes them.
- q: >-
    Your crate's `cargo check` after any edit got slower after the team added `Serialize` and `Deserialize` to 2,000 types. Where is the time going, according to this lesson's measurement?
  options: ["Type-checking `serde_json`, which is generic over every type", "Re-expanding the derives, which run again whenever the crate is recompiled", "Linking, because serde code is linked into every binary", "Compiling `syn` and `quote` again on every edit"]
  answer: 1
  explanation: >-
    syn and quote are dependencies, built once and cached; they cost the clean build. Derives run as part of compiling your crate, so every recompile re-expands them: 100 serde-derived structs grew from 799 to 39,304 lines and added about a quarter of a second to each check here. Moving rarely edited serialised types into their own crate stops edits elsewhere from re-expanding them. cargo check does not link.
- q: |-
    `retry!` is the macro from the start of this lesson. What does `load` return when `fetch` fails with a timeout the first time and would succeed the second?

    ```rust fragment
    fn load() -> Result<u32, String> {
        retry!(3, {
            let raw = fetch()?;
            parse(&raw)
        })
    }
    ```
  options: ["`Err` from the first attempt: `?` returns from `load` itself", "`Err` after three attempts, because the error is cached", "It does not compile: `?` is not allowed inside a macro argument", "`Ok`, because `retry!` catches the error and tries again"]
  answer: 0
  explanation: >-
    A declarative macro pastes the block into load, so the ? in it is a ? in load and returns the first Err immediately, before the macro's loop sees it. That is the hidden control flow a reviewer looks for. With a function taking a closure, ? returns from the closure, the retry loop sees the Err, and the second attempt succeeds.
```
