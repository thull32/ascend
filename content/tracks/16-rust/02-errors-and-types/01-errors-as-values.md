---
slug: errors-as-values
title: "Errors as values: Result, Option, ? and what a panic is for"
description: Read and write ?-based Rust and say what it expands to, treat each From impl as a design decision, choose between Option and Result and the combinator that fits, and hold an unwrap/expect/panic policy a team can enforce with clippy, with the run-time cost of a panic measured.
minutes: 57
difficulty: medium
tags: [rust, errors, result, option, panic, clippy, languages]
---
Here is a Python function that has been in production for years. It parses one line of an order export:

```python
from dataclasses import dataclass


@dataclass
class OrderLine:
    sku: str
    quantity: int
    price_cents: int


def parse_line(line: str) -> OrderLine:
    sku, quantity, price = line.split(",")
    return OrderLine(sku.strip(), int(quantity), int(price))


def import_orders(csv: str) -> list[OrderLine]:
    return [parse_line(line) for line in csv.splitlines()[1:]]
```

Its error contract is invisible. A bad quantity raises `ValueError: invalid literal for int() with base 10: ' two'`; a short line raises `ValueError: not enough values to unpack (expected 3, got 2)`. Same type, different text, and nothing in the signature says either can happen. Callers find out from production, and the job runner's top-level `except Exception` logs it and moves on.

Here is the same function in the first month of writing Rust. It compiles, its tests pass, and it is what most people write once the compiler has told them that `parse` returns a `Result`:

```rust
#[derive(Debug)]
pub struct OrderLine {
    pub sku: String,
    pub quantity: u32,
    pub price_cents: u64,
}

pub fn parse_line(line: &str) -> Result<OrderLine, String> {
    let parts: Vec<&str> = line.split(',').collect();
    if parts.len() != 3 {
        return Err(format!("expected 3 fields, got {}", parts.len()));
    }
    let sku = parts[0].trim().to_string();
    match parts[1].trim().parse::<u32>() {
        Ok(quantity) => match parts[2].trim().parse::<u64>() {
            Ok(price_cents) => Ok(OrderLine {
                sku,
                quantity,
                price_cents,
            }),
            Err(e) => Err(format!("bad price: {}", e)),
        },
        Err(e) => Err(format!("bad quantity: {}", e)),
    }
}

pub fn import(csv: &str) -> Vec<OrderLine> {
    // The export job writes this file, so every line is valid.
    csv.lines()
        .skip(1)
        .map(|line| parse_line(line).unwrap())
        .collect()
}
```

A Rust reviewer leaves four comments.

1. **`Result<OrderLine, String>` is Python's `ValueError` with extra steps.** The caller can print the error and nothing else. Deciding to skip a line with a bad price but abort on a malformed file means matching on the text, and the next person to reword a message breaks that caller silently. The message also lost the value: `parse_line("B-7, two, 99")` returns `Err("bad quantity: invalid digit found in string")`, without saying which value was bad.
2. **The pyramid.** The success case sits three levels deep, and the errors are listed in the reverse order of the checks that produce them. Every new field adds a level.
3. **`unwrap()` on input.** The comment is the proof that it cannot fail, and the proof lives outside the code. The day the export job changes, `import` takes the process down (output below).
4. **Check here, index there.** `parts[0]` is safe because of the `len` check four lines up. Move either line and it becomes a panic. The check and the use should be one step that the compiler sees.

```text
thread 'main' (404050) panicked at examples/habit.rs:31:38:
called `Result::unwrap()` on an `Err` value: "bad quantity: invalid digit found in string"
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

The process exits with status 101. There is no `except Exception` above it to catch this: a panic is not an exception, as the rest of this lesson shows.

## The idiom: the failure is part of the type

```rust
use std::fmt;
use std::num::ParseIntError;

#[derive(Debug, PartialEq, Eq)]
pub struct OrderLine {
    pub sku: String,
    pub quantity: u32,
    pub price_cents: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LineError {
    FieldCount(usize),
    Quantity(ParseIntError),
    Price(ParseIntError),
}

impl fmt::Display for LineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LineError::FieldCount(n) => write!(f, "expected 3 fields, found {n}"),
            LineError::Quantity(e) => write!(f, "invalid quantity: {e}"),
            LineError::Price(e) => write!(f, "invalid price: {e}"),
        }
    }
}

impl std::error::Error for LineError {}

pub fn parse_line(line: &str) -> Result<OrderLine, LineError> {
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    let &[sku, quantity, price] = fields.as_slice() else {
        return Err(LineError::FieldCount(fields.len()));
    };
    Ok(OrderLine {
        sku: sku.to_string(),
        quantity: quantity.parse().map_err(LineError::Quantity)?,
        price_cents: price.parse().map_err(LineError::Price)?,
    })
}

#[derive(Debug)]
pub enum ImportError {
    MissingHeader,
    Line { number: usize, source: LineError },
}

pub fn import(csv: &str) -> Result<Vec<OrderLine>, ImportError> {
    let mut lines = csv.lines();
    lines.next().ok_or(ImportError::MissingHeader)?;
    lines
        .enumerate()
        .map(|(i, line)| {
            parse_line(line).map_err(|source| ImportError::Line {
                number: i + 2,
                source,
            })
        })
        .collect()
}

fn main() {
    let csv = "sku,quantity,price_cents\nA-1, 2, 250\nB-7, two, 99";
    println!("{:?}", import(csv));
    println!("{:?}", import(""));
    if let Err(e) = parse_line("B-7, 1") {
        println!("{e}");
    }
}
```

```text
Err(Line { number: 3, source: Quantity(ParseIntError { kind: InvalidDigit }) })
Err(MissingHeader)
expected 3 fields, found 2
```

What each piece buys:

- **An enum with a variant per failure.** A caller can `match` on `LineError::Price` and the compiler tells it when a new variant appears. The cause travels inside the variant, so nothing is flattened into text until something prints it. Shaping these enums around what callers can do is the subject of the lesson on `thiserror`; notice for now that `Display` and `Error` took fifteen lines of boilerplate by hand.
- **`let … else` with a slice pattern.** The length check and the bindings are one statement, so there is no index left to get wrong. `let … else` (stable since Rust 1.65) binds on the happy path and must diverge (`return`, `continue`, `break`, panic) otherwise.
- **`map_err(LineError::Quantity)`.** A tuple variant is also a function from its field to the enum, so it can be passed to `map_err` directly. The conversion says which field failed, which is exactly what the `String` version lost.
- **`collect()` into a `Result`.** `Result<Vec<T>, E>` implements `FromIterator`, stopping at the first `Err`. You need it here because `?` inside the closure would return from the closure, not from `import`.

## What `?` does, traced

The Rust Reference defines `?` in "The try propagation expression": applied to `Err(e)` it returns `Err(From::from(e))` from the enclosing function; applied to `None` it returns `None`; otherwise it evaluates to the unwrapped value. So this line from `parse_line`:

```rust
use std::num::ParseIntError;

#[derive(Debug)]
pub enum LineError {
    Quantity(ParseIntError),
}

pub fn quantity(raw: &str) -> Result<u32, LineError> {
    // let q = raw.parse().map_err(LineError::Quantity)?; is, in effect:
    let q = match raw.parse::<u32>().map_err(LineError::Quantity) {
        Ok(v) => v,
        Err(e) => return Err(From::from(e)),
    };
    Ok(q)
}
```

Trace `import` on the three-line file above, one expression at a time:

| Step | Expression | Value | What `?` or `collect` does |
|---|---|---|---|
| 1 | `lines.next().ok_or(MissingHeader)` | `Ok("sku,quantity,price_cents")` | Unwraps; the header is discarded |
| 2 | `parse_line("A-1, 2, 250")`: the slice pattern | `["A-1", "2", "250"]` | Matches, binds three `&str` |
| 3 | `"2".parse().map_err(Quantity)` | `Ok(2)` | Unwraps to `2` |
| 4 | `"250".parse().map_err(Price)` | `Ok(250)` | Unwraps; `parse_line` returns `Ok(OrderLine { .. })` |
| 5 | `"two".parse::<u32>()` | `Err(ParseIntError { kind: InvalidDigit })` | Not yet at a `?` |
| 6 | `.map_err(LineError::Quantity)?` | `Err(Quantity(..))` | Returns `Err(From::from(Quantity(..)))`; `From<T> for T` is the identity |
| 7 | the closure's `map_err` in `import` | `Err(Line { number: 3, source: Quantity(..) })` | Adds what only `import` knows: the line number |
| 8 | `collect::<Result<Vec<_>, _>>()` | the same `Err` | Stops; `"99"` is never parsed |

In step 6 the `From::from` call does nothing, because the error is already a `LineError`. It does something the moment the two types differ, and that is where error design happens. (The `Try` trait behind `?` is unstable, so on stable Rust you cannot make your own types work with `?`; `Result`, `Option` and a few standard types are the whole list.)

## `From` turns conversion into a design decision

Read a file inside a function that returns your own error type, and `?` stops compiling:

```rust fails
use std::fs;
use std::path::Path;

#[derive(Debug)]
pub enum ImportError {
    MissingHeader,
}

pub fn line_count(path: &Path) -> Result<usize, ImportError> {
    let text = fs::read_to_string(path)?;
    let mut lines = text.lines();
    lines.next().ok_or(ImportError::MissingHeader)?;
    Ok(lines.count())
}
```

```text
error[E0277]: `?` couldn't convert the error to `ImportError`
  --> examples/e0277.rs:10:40
   |
 9 | pub fn line_count(path: &Path) -> Result<usize, ImportError> {
   |                                   -------------------------- expected `ImportError` because of this
10 |     let text = fs::read_to_string(path)?;
   |                ------------------------^ the trait `From<std::io::Error>` is not implemented for `ImportError`
   |                |
   |                this can't be annotated with `?` because it has type `Result<_, std::io::Error>`
   |
note: `ImportError` needs to implement `From<std::io::Error>`
  --> examples/e0277.rs:5:1
   |
 5 | pub enum ImportError {
   | ^^^^^^^^^^^^^^^^^^^^
   = note: the question mark operation (`?`) implicitly performs a conversion on the error value using the `From` trait
```

The compiler offers one fix. There are two, and they are not equivalent:

```rust
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum ImportError {
    MissingHeader,
    Io(io::Error),
    Read { path: PathBuf, source: io::Error },
}

// What the compiler's note asks for: every io::Error converts the same way.
impl From<io::Error> for ImportError {
    fn from(e: io::Error) -> Self {
        ImportError::Io(e)
    }
}

pub fn line_count(path: &Path) -> Result<usize, ImportError> {
    let text = fs::read_to_string(path)?; // From::from(e) builds ImportError::Io
    let mut lines = text.lines();
    lines.next().ok_or(ImportError::MissingHeader)?;
    Ok(lines.count())
}

// What the call site knows, kept: which file.
pub fn line_count_with_path(path: &Path) -> Result<usize, ImportError> {
    let text = fs::read_to_string(path).map_err(|source| ImportError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let mut lines = text.lines();
    lines.next().ok_or(ImportError::MissingHeader)?;
    Ok(lines.count())
}

fn main() {
    let path = Path::new("exports/2026-12-01.csv");
    println!("{:?}", line_count(path));
    println!("{:?}", line_count_with_path(path));
}
```

```text
Err(Io(Os { code: 2, kind: NotFound, message: "No such file or directory" }))
Err(Read { path: "exports/2026-12-01.csv", source: Os { code: 2, kind: NotFound, message: "No such file or directory" } })
```

The first is the classic Rust log line: "No such file or directory", which file unknown. A `From` impl has three properties that make it a decision rather than plumbing:

- **Global.** Every `?` on an `io::Error` anywhere in the crate now converts the same way, including the ones written next year for a different file.
- **Invisible.** No call site shows the conversion. A reviewer reading `fs::read_to_string(path)?` cannot see what the caller will receive.
- **Public.** On a `pub` error type, the impl is part of your API. Downstream code relies on it, and removing it is a breaking change.

So the rule is: implement `From` when the conversion needs nothing from the call site, because the source error is already complete for your caller (a store's own error wrapped whole, or the `#[from] sea_orm::DbErr` on this app's `AppError` that [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) traces). Use `map_err` at the call site when it knows something the error does not: which file, which field, which line. A quick test: if two call sites would want two different variants from the same source type, `From` is wrong for that type. Applications get a lighter version of `map_err` in `anyhow`'s `.context()`, which the lesson on `anyhow` covers.

The same mechanism explains why `?` compiles anywhere the return type is `Box<dyn Error>`: the standard library implements `From<E> for Box<dyn Error>` for every `E: Error`. The conversion always succeeds, and the caller gets back something it can only print or downcast. The boxed form also fails to cross threads, which surprises people the first time they `tokio::spawn` a function that returns one (output abridged):

```rust fails
use std::error::Error;

async fn price_cents(sku: &str) -> Result<u64, Box<dyn Error>> {
    let n: u64 = sku.trim_start_matches("A-").parse()?;
    Ok(n * 100)
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let handle = tokio::spawn(async { price_cents("A-7").await });
    println!("{:?}", handle.await);
}
```

```text
error[E0277]: `dyn std::error::Error` cannot be sent between threads safely
   --> src/main.rs:10:31
    |
 10 |     let handle = tokio::spawn(async { price_cents("A-7").await });
    |                  ------------ ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ `dyn std::error::Error` cannot be sent between threads safely
    |                  |
    |                  required by a bound introduced by this call
    |
    = help: the trait `Send` is not implemented for `dyn std::error::Error`
note: required because it appears within the type `Result<u64, Box<dyn std::error::Error>>`
note: required by a bound in `tokio::spawn`
```

`Box<dyn Error + Send + Sync>` compiles, which is why the Rust API Guidelines' C-GOOD-ERR asks error types to be `Send` and `Sync`.

## `Option` or `Result`

`Option` says absence is an ordinary answer; `Result` says the caller asked for something that could not be done, and here is why. The standard library is consistent about it: `HashMap::get`, `Vec::pop`, `str::find` and `Iterator::next` return `Option`, because "not there" is a normal outcome, while `str::parse` and `File::open` return `Result`, because the caller needs the reason. Python has the same split in `d.get(k)` against `d[k]` raising `KeyError`; Rust makes you pick it in the signature.

A test that works in review: if the `None` would need a sentence in a log line to be understood, it is an error and wants a `Result`. The converse matters as much. In the inventory exercise below, `available(sku)` returns `Option<u32>`: `None` means the shop never stocked the item, `Some(0)` means it sold out. Returning a plain `u32` with 0 for both would erase a distinction the caller acts on.

Two shapes come up constantly when the two types nest. "Optional, but must be valid when present" (a `limit` query parameter, a `POOL_SIZE` variable) is `Result<Option<T>, E>`: the outer `Result` is what the caller propagates with `?`, and what is left is a plain `Option` to default. You usually arrive at the other order, `Option<Result<T, E>>`, by mapping a parse over an optional value, and `transpose` flips it. `?` does not convert between `Option` and `Result` (The Rust Programming Language, "Where to Use the `?` Operator"), so the conversion is always written: `ok_or` from `Option` to `Result`, `.ok()` the other way.

## The combinators the ecosystem writes

```rust
use std::collections::HashMap;
use std::num::ParseIntError;

#[derive(Debug)]
pub enum SettingsError {
    Missing(&'static str),
    Invalid {
        var: &'static str,
        source: ParseIntError,
    },
}

#[derive(Debug)]
pub struct Settings {
    pub database_url: String,
    pub pool_size: u32,
    pub replica_url: Option<String>,
    pub allowed_origins: Vec<String>,
}

pub fn settings(vars: &HashMap<&str, &str>) -> Result<Settings, SettingsError> {
    // Required: absence is an error, so the Option becomes a Result.
    let database_url = vars
        .get("DATABASE_URL")
        .ok_or(SettingsError::Missing("DATABASE_URL"))?;

    // Optional, but malformed is an error: Option<Result<_>> turned inside out.
    let pool_size = vars
        .get("POOL_SIZE")
        .map(|v| v.parse())
        .transpose()
        .map_err(|source| SettingsError::Invalid {
            var: "POOL_SIZE",
            source,
        })?
        .unwrap_or(10);

    // Optional, and an empty value means "not set".
    let replica_url = vars
        .get("REPLICA_URL")
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string());

    // Optional list: absent means empty.
    let allowed_origins = vars
        .get("ALLOWED_ORIGINS")
        .map(|v| v.split(',').map(String::from).collect())
        .unwrap_or_default();

    Ok(Settings {
        database_url: database_url.to_string(),
        pool_size,
        replica_url,
        allowed_origins,
    })
}

fn main() {
    let bad = HashMap::from([("DATABASE_URL", "postgres://db/app"), ("POOL_SIZE", "ten")]);
    println!("{:?}", settings(&bad));
    println!("{:?}", settings(&HashMap::new()));
    let lenient: u32 = bad
        .get("POOL_SIZE")
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    println!("{lenient}");
}
```

```text
Err(Invalid { var: "POOL_SIZE", source: ParseIntError { kind: InvalidDigit } })
Err(Missing("DATABASE_URL"))
10
```

| You have | You want | Write | Notes |
|---|---|---|---|
| `Option<T>`; absence is the caller's mistake | `Result<T, E>` | `.ok_or(E)?` | `.ok_or_else(\|\| E)` when building `E` costs something (it allocates, or formats); clippy's `unnecessary_lazy_evaluations` (style) flags the closure when it does not |
| `Result<T, E1>` | `Result<T, E2>` with context | `.map_err(\|source\| E2::X { ctx, source })?` | The call site adds what the error cannot know |
| `Option<T>` or `Result<T, E>` | `T` with a fallback | `.unwrap_or(v)`, `.unwrap_or_else(f)`, `.unwrap_or_default()` | clippy's `unwrap_or_default` (style) suggests the last when you spell out an empty value |
| `Option<Result<T, E>>` | `Result<Option<T>, E>` | `.transpose()?` | The "optional but must be valid" shape |
| A value, then a step that may itself fail | One chain | `.and_then(f)` | Earns its place inside closures and iterator chains, where `?` cannot reach; in a function body two lines with `?` usually read better |
| An `Option` or `Result` you need to bind or leave | A binding on the happy path | `let Some(x) = opt else { return … };` | clippy's `manual_let_else` (pedantic) finds the `match` that should be this |
| Something to do only when present | A branch | `if let Some(x) = opt { … }` | Since Rust 1.88, in edition 2024, `if let` conditions chain with `&&` |
| `Result<T, E>` you are choosing to discard | `Option<T>` | `.ok()` | A decision: in the last lines above, `POOL_SIZE=ten` silently became 10 |

The last row is the one reviewers ask about. `.and_then(|v| v.parse().ok())` turns "the operator mistyped the pool size" into "the operator did not set it", and nobody finds out until the pool is too small under load.

### When a `match` is clearer

Combinators win when each step is a one-line transformation on the success path. A `match` wins when the arms do different, real work, and above all when you discriminate between errors:

```rust
use std::path::Path;
use std::{fs, io};

/// A missing overrides file means "no overrides"; any other I/O failure is real.
fn read_overrides(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

fn main() {
    println!("{:?}", read_overrides(Path::new("overrides.toml")));
    println!(
        "{:?}",
        read_overrides(Path::new("/root/overrides.toml")).map_err(|e| e.kind())
    );
}
```

```text
Ok("")
Err(PermissionDenied)
```

The `or_else` version of this fits on one line and hides the guard inside a closure; the `match` puts the one recoverable case in plain view, next to the cases that are not.

## What a panic is for

The standard library's `std::error` module, in "Error Handling In Rust", says Rust has two systems: panics, which are "most commonly used to represent bugs that have been detected in your program", and `Result`, for "anticipated runtime failure modes". The Rust Programming Language's chapter "To `panic!` or Not to `panic!`" gives the same split as a test: panic when the code could end up in a *bad state*, one where an assumption, guarantee, contract or invariant has been broken, which is unexpected rather than something that will happen occasionally (like a user typing the wrong format). When failure is expected, return a `Result`: its examples are a parser given malformed data and an HTTP request that hits a rate limit.

A shorter version you can apply in review: **a panic is a bug report, so ask who fixes the bug.** If the fix is in this code (an index computed wrong, an invariant the type should have kept), a panic is honest. If the fix is in the input, the environment, the configuration or another service, nothing is wrong with this code, and the failure is a `Result`. The panic in the opening `import` fails that test: the bad line is the export job's problem, and a panic makes it this process's crash.

The standard library practises what it preaches. Where an operation's failure is a caller's bug, it panics, documents the panic, and offers a twin that returns the failure as a value:

| Panics | Non-panicking twin | Why the panicking one exists |
|---|---|---|
| `v[i]`, `&s[a..b]` | `v.get(i)`, `s.get(a..b)` | An index is usually computed by your own logic, so out of bounds is a bug |
| `a + b` overflow (debug builds; release wraps) | `checked_add`, `saturating_add`, `wrapping_add` | Overflow is rarely intended; the twin states what you meant |
| `x / 0` | `checked_div` | Same |
| `RefCell::borrow_mut` while borrowed | `try_borrow_mut` | A double borrow is a logic error in single-threaded code |
| `Vec::reserve` beyond `isize::MAX` bytes | `try_reserve` | Matters only when the size comes from outside |
| `Mutex::lock` returns `Result` | (the `Result` is the twin) | Poisoning, below; the documented convention is to unwrap it |

The naming carries the convention: `checked_` returns an `Option`, `try_` a `Result`, and the Rust API Guidelines' C-FAILURE asks every public function that can panic to say when in a "Panics" section of its docs (clippy's `missing_panics_doc`, pedantic, finds the ones that do not).

## What a panic does at run time

With the default panic strategy, `unwind`, a panic does three things in order. The **panic hook** runs and prints the message to stderr; `unwrap` and `expect` are `#[track_caller]`, which is why the location in the opening output is the caller's line and not a line inside the standard library. The stack **unwinds**: each frame's live values are dropped in reverse order, so files close and lock guards release. Unwinding stops at the **thread boundary**. If that thread is `main`, the process exits with status 101; if it is a spawned thread, the thread ends and `join()` returns `Err`, while every other thread keeps running.

A lock guard released during unwinding also *poisons* its `std::sync::Mutex`, and the reason is visible in a two-line transfer:

```rust
use std::sync::{Arc, Mutex};
use std::thread;

fn main() {
    // Invariant: the two balances always sum to 150.
    let balances = Arc::new(Mutex::new(vec![100_u64, 50]));
    let shared = Arc::clone(&balances);
    let transfer = thread::spawn(move || {
        let mut b = shared.lock().unwrap();
        b[0] -= 30; // debit
        let to = b.len(); // bug: should be 1
        b[to] += 30; // credit panics, with the lock held
    });
    println!("thread failed: {}", transfer.join().is_err());
    println!("poisoned: {}", balances.is_poisoned());
    match balances.lock() {
        Ok(b) => println!("{b:?}"),
        Err(poisoned) => println!("half-done transfer: {:?}", *poisoned.into_inner()),
    }
}
```

```text
thread '<unnamed>' (216235) panicked at examples/poison.rs:12:10:
index out of bounds: the len is 2 but the index is 2
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
thread failed: true
poisoned: true
half-done transfer: [70, 50]
```

The data under the lock sums to 120: the debit happened and the credit did not. The `Mutex` documentation's "Poisoning" section describes the convention: most code unwraps `lock()`, so a panic in one thread propagates to the others "to ensure that a possibly invalid invariant is not witnessed". That is the one `unwrap` the standard library itself recommends.

Tokio adds its own boundary. Every task runs inside the runtime's equivalent of `catch_unwind`, so a panicking task does not take the runtime's thread down; the `JoinHandle` documentation says panics in a spawned task "are caught by Tokio", and awaiting the handle yields a `JoinError` whose `is_panic()` is true (Tokio 1.54.2):

```rust
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let worker = tokio::spawn(async {
        let batch: Vec<u64> = Vec::new();
        batch[0] // bug: the batch can be empty
    });
    let healthy = tokio::spawn(async { "other tasks keep running" });

    println!("{}", healthy.await.unwrap());
    match worker.await {
        Ok(first) => println!("first = {first}"),
        Err(e) if e.is_panic() => println!("worker panicked: {e}"),
        Err(e) => println!("worker was cancelled: {e}"),
    }
}
```

```text
thread 'main' (443850) panicked at src/main.rs:5:14:
index out of bounds: the len is 0 but the index is 0
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
other tasks keep running
worker panicked: task 1 panicked with message "index out of bounds: the len is 0 but the index is 0"
```

If nobody holds the handle, the task is detached and the stderr line above is the only trace of the panic. Go behaves the other way: an unrecovered panic in a goroutine you started kills the whole process ([Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials)).

With `panic = "abort"` in a Cargo profile, the hook still prints, then the process aborts at once: no unwinding, no destructors, nothing to catch. The same index-out-of-bounds program, built with `-C panic=abort`, exited with status 134 (SIGABRT) and never reached the line after its `catch_unwind`. Two further cases abort whatever the strategy: a destructor that panics while the stack is already unwinding (the API Guidelines' C-DTOR-FAIL), and, since Rust 1.81, a panic that reaches the edge of an `extern "C"` function. Your exercise sandbox is a third: the `wasm32-wasip1` target has no unwinding, so each test runs in its own process and a panic fails only the test it happens in.

### `catch_unwind` is not `try`/`except`

`std::panic::catch_unwind` turns an unwinding panic into an `Err`, which makes it look like `except`. Its documentation says it is not recommended for a general try/catch mechanism, and four facts explain why. It catches nothing under `panic = "abort"`, so its behaviour depends on a profile setting the function cannot see. It requires the closure to be `UnwindSafe`, a bound that exists because state touched before the panic may be half-updated, as in the transfer above. The panic hook has already printed by the time it returns. And it is slow, measured with `rustc 1.98.1 -O` on a Ryzen 9 9950X3D under WSL2, best of three rounds of 200,000 calls (rounds varied by up to 2.5× on this shared machine):

| Failure path | Cost per call |
|---|---|
| Return `Err` from a failed `"x9".parse::<u32>()` | about 1 ns |
| `catch_unwind` around the same parse plus `unwrap`, panic hook silenced | about 1.4 µs |
| The same, panicking 20 frames deep | about 3 µs |
| The same, with the default hook printing its message | about 8 µs |
| Python 3.14 `raise ValueError` caught by `except` (no raise: 60–70 ns) | 0.6–0.8 µs |

Returning an error costs what returning a value costs (the successful parse also measured about 1 ns), which is why Rust can afford to make every failure explicit. A caught panic costs a thousand times more and pays for a stack walk. Python's numbers explain the habit you are unlearning: raising there costs about ten times a normal call, cheap enough that `StopIteration` and `KeyError` serve as ordinary control flow. The legitimate uses of `catch_unwind` are boundaries that must not let a panic through: an FFI entry point, a thread pool or runtime isolating one job from the rest (Tokio does this for you), a test harness.

## What the community settled on, and where it still argues

The written-down consensus is broad.

- **The Rust Programming Language**, chapter 9: return `Result` when failure is expected; `unwrap` and `expect` belong in examples, prototypes ("clear markers in your code for when you're ready to make your program more robust") and tests; and, in "When You Have More Information Than the Compiler", `expect` is right when other logic guarantees success, with the reason in the message. It adds that in production code most Rustaceans choose `expect` over `unwrap`.
- **The standard library**: `Result::expect`'s "Recommended Message Style" and `std::error`'s "Common Message Styles" ask for messages that state the precondition, phrased with "should" (`"env variable `IMPORTANT_PATH` should be set by `wrapper_script.sh`"`), not messages that describe the failure (`"failed to read env var"`), which repeat what the source error already says.
- **The Rust API Guidelines**: C-GOOD-ERR (error types implement `std::error::Error`, are `Send` and `Sync`, never `()`), C-FAILURE (document "Errors" and "Panics"), and C-QUESTION-MARK, "Examples use `?`, not `try!`, not `unwrap`", because example code gets copied verbatim.
- **Clippy** ships the enforcement but leaves it off. `unwrap_used`, `expect_used`, `panic` and `indexing_slicing` are all in the `restriction` group, allowed by default, and clippy's own `blanket_clippy_restriction_lints` warns against enabling that group wholesale: pick lints one at a time. `unwrap_used` has a configuration key, `allow-unwrap-in-tests`, and `allow-unwrap-types` exempts listed types, with `std::sync::LockResult` as the documented example.

Three disagreements are live.

**How hard to ban `unwrap`.** Andrew Gallant (the author of ripgrep and the `regex` crate) argues in ["Using unwrap() in Rust is Okay"](https://burntsushi.net/unwrap/) (2022) that a panic signals a bug, that `unwrap` is fine wherever its failure would be one, and that linting it is not worth the cost, partly because indexing and arithmetic panic too. That last point is stronger than it looks: with `unwrap_used`, `expect_used`, `panic` and `indexing_slicing` all enabled on clippy 0.1.98, `env["TIMEOUT_SECS"]` on a `HashMap` still compiled without a warning and panicked at run time on a missing key. On the other side are teams whose post-mortems name an `unwrap` (the production section below has one).

**`expect` or `unwrap` with a comment.** The Book and the standard library prefer `expect`. Gallant prefers `expect` too, but calls many messages noise and uses `unwrap` when the reason is obvious from the line itself.

**`Box<dyn Error>` in examples.** The Book uses `fn main() -> Result<(), Box<dyn Error>>`, and the API Guidelines' C-QUESTION-MARK template hides exactly that signature in doc examples. The case against it is that readers copy the signature into library code, where it erases the error type, and into async code, where it is not `Send`.

This course's position, and the configuration that enforces it:

```toml
# Cargo.toml (Cargo reads the [lints] table from 1.74 on)
[lints.clippy]
unwrap_used = "warn"                      # CI runs clippy with -D warnings
allow_attributes_without_reason = "warn"  # every #[allow] says why
```

```toml
# clippy.toml
allow-unwrap-in-tests = true
```

1. **Lint `unwrap`, allow `expect`.** The value of `unwrap_used` is that it forces a decision at every site: propagate the failure, or write down why it cannot happen. An `expect` with a "should" message is the written-down form, so linting `expect` too would remove the only good answer. This is Gallant's view of panics with one more step: the reason a panic is a bug gets recorded where the next reader needs it.
2. **`expect` messages state the invariant**, in the standard library's "should" style. A message that restates the failure is sent back in review.
3. **`expect_used`, `panic` and `indexing_slicing` stay off by default**, and go on, with `#![warn(...)]` at the top of the module, for code that must not panic on hostile input: request parsing in a proxy, a decoder for an untrusted format.
4. **`Box<dyn Error + Send + Sync>` is fine in `main`, tests and examples**, and never in a library's public signature.

## When to break the rule

- **Tests: `unwrap` beats `?`.** A failing test that uses `?` reports `Error: ParseIntError { kind: InvalidDigit }` and nothing else. The same test with `unwrap` reports `panicked at src/lib.rs:19:38`, the line that failed, because the panic carries a location and the returned error does not. That is why clippy's test escape hatch exists.
- **Provable invariants**: a literal (`"0.0.0.0:8080".parse::<SocketAddr>().expect("a literal socket address should parse")`), a value the type's own methods guarantee (the inventory exercise's `release` has one), or a `const` block, where `const { NonZeroUsize::new(1).unwrap() }` fails at compile time if it fails at all (clippy's `allow-unwrap-in-consts` is on by default for that reason).
- **Start-up**: a missing secret at boot should stop the process before it takes traffic. Panicking does that, but an error returned from `main` does it with exit status 1 and a message an operator can act on, and the configuration lesson in the services module builds that shape.
- **Hot loops with a proven index**: rewrite with iterators first (the lesson on iterators measures it). If indexing must stay and `indexing_slicing` is on, scope the exception with `#[expect(clippy::indexing_slicing, reason = "…")]`. The `expect` lint level (Rust 1.81) warns when the lint stops firing, so the exception cannot outlive its reason.
- **Prototypes**: `unwrap` freely; when the prototype turns into a product, `unwrap_used` lists every site you deferred.
- **FFI edges**: never let a panic cross. Wrap the body in `catch_unwind` and return an error code.

## How it fails in production

**Symptom: HTTP 5xx across a whole fleet, every node at once, logging `thread fl2_worker_thread panicked: called Result::unwrap() on an Err value`.** This is Cloudflare's outage of 18 November 2025, from its post-mortem ["Cloudflare outage on November 18, 2025"](https://blog.cloudflare.com/18-november-2025-outage/) (2025). Diagnosis: a database permissions change made the query that generates a bot-management feature file return duplicate rows, and the file doubled in size. The new FL2 proxy preallocates memory for at most 200 features (about 60 were in use); the oversized file exceeded the limit, the bot-management module returned an error, and, as the logged message shows, the code that received it called `unwrap`. The older proxy, fed the same file, kept serving with every bot score at zero. Main impact lasted from 11:20 to 14:30 UTC. The fix the post-mortem lists first is the lesson of this section: harden ingestion of Cloudflare-generated configuration files the same way as user input. Data from another system is input. Validate it, keep serving with the last known good version when it is bad, and alert.

**Symptom: a background consumer stops; queue depth climbs for hours; the structured logs show no error.** Diagnosis: a panic in a spawned task whose `JoinHandle` was dropped. Tokio caught it, the task ended, and the only trace was one unstructured line on stderr, which the log pipeline dropped or nobody searched. Fix: own every task. Keep handles in a `JoinSet` or a supervisor loop that logs each `JoinError` and restarts the worker, and install a panic hook (`std::panic::set_hook`) that reports through `tracing` like every other error. A service that would rather restart than run degraded can use `panic = "abort"` and let the orchestrator restart it.

**Symptom: after one request panics, every request that touches a shared cache fails until the pod restarts.** Diagnosis: the panic happened while a `std::sync::Mutex` guard was held, the mutex is poisoned, and every `lock().unwrap()` after it panics in turn. That is poisoning working as designed: the data may be the half-applied transfer above. Fix: first the bug. Then keep panicking operations out of critical sections, and decide per lock what poisoning means. If the data can be validated or rebuilt, recover with `PoisonError::into_inner` and `clear_poison` (Rust 1.77); if it cannot, let the process die and restart rather than limp. The [races, mutexes and invariants](/learn/systems/concurrency/races-mutexes-and-invariants) lesson covers why a critical section is where invariants are briefly false.

## What a reviewer flags

- **`Result<T, String>` or `Box<dyn Error>` in a library signature.** Return a typed error a caller can match on.
- **`unwrap()` on anything from input, configuration, the network or another service.** Propagate with `?` and context; the Cloudflare outage is the citation.
- **A check followed by an unwrap** (`contains_key` then `get(..).unwrap()`, `is_some()` then `unwrap()`). Fuse them: `get(..).ok_or(..)?` or `let … else`, so the proof and the use cannot drift apart.
- **`map_err(|_| …)` and `.ok()` that drop the cause.** Keep the source in the variant; clippy's `map_err_ignore` (restriction) finds the first.
- **A `From` impl where the call site has context.** If the error needs a field name or a path, convert with `map_err` where they are in scope.
- **`expect("failed to …")`.** State the invariant: "… should …".
- **`a - b` on input-derived unsigned values.** It panics in debug builds and wraps in release; `checked_sub` and an error.
- **`catch_unwind` as error handling, or a spawned `JoinHandle` that nobody awaits.** The first is a `Result` in disguise; the second hides panics.

## Exercises

```exercise
id: convert-errors-on-purpose
title: "Fix it: make `?` compile without losing which field failed"
prompt: |
  `page_of_orders` serves `GET /orders?customer=42&page=2&per_page=20`, and it does not compile:
  four `?`s cannot convert their errors into `RequestError`. The compiler's note suggests `From`
  impls. One of the two error types deserves one. The other does not, because a `From` impl cannot
  know which query parameter failed, and the tests ask for the parameter's name. A request with
  `page=0` must also come back as an error, not a crash.

  Leave `StoreError`, `Store` and the variants of `RequestError` as they are. Done when the tests
  pass and clippy is quiet with `unwrap_used` added.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;
    use std::fmt;
    use std::num::ParseIntError;

    /// The order store's error type. It belongs to another module: leave it as it is.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum StoreError {
        Unavailable,
        UnknownCustomer(u64),
    }

    /// An in-memory stand-in for the order store.
    pub struct Store {
        pub up: bool,
        pub orders: HashMap<u64, Vec<u64>>,
    }

    impl Store {
        pub fn orders_for(&self, customer: u64) -> Result<Vec<u64>, StoreError> {
            if !self.up {
                return Err(StoreError::Unavailable);
            }
            self.orders
                .get(&customer)
                .cloned()
                .ok_or(StoreError::UnknownCustomer(customer))
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum RequestError {
        Missing(&'static str),
        BadNumber {
            field: &'static str,
            source: ParseIntError,
        },
        OutOfRange(&'static str),
        Store(StoreError),
    }

    impl fmt::Display for RequestError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                RequestError::Missing(field) => write!(f, "missing query parameter `{field}`"),
                RequestError::BadNumber { field, .. } => write!(f, "`{field}` is not a number"),
                RequestError::OutOfRange(field) => write!(f, "`{field}` is out of range"),
                RequestError::Store(_) => write!(f, "the order store failed"),
            }
        }
    }

    impl std::error::Error for RequestError {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            match self {
                RequestError::BadNumber { source, .. } => Some(source),
                _ => None,
            }
        }
    }

    /// `GET /orders?customer=42&page=2&per_page=20`: one page of a customer's order ids.
    /// Pages count from 1; `page` defaults to 1 and `per_page` to 20.
    pub fn page_of_orders(store: &Store, query: &str) -> Result<Vec<u64>, RequestError> {
        let params: HashMap<&str, &str> = query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .collect();

        let customer = params
            .get("customer")
            .ok_or(RequestError::Missing("customer"))?
            .parse::<u64>()?;
        let page = params.get("page").unwrap_or(&"1").parse::<usize>()?;
        let per_page = params.get("per_page").unwrap_or(&"20").parse::<usize>()?;

        let orders = store.orders_for(customer)?;
        Ok(orders
            .into_iter()
            .skip((page - 1) * per_page)
            .take(per_page)
            .collect())
    }
test_file:
  rust: |
    use exercise::*;
    use std::collections::HashMap;
    use std::num::IntErrorKind;

    fn store() -> Store {
        Store {
            up: true,
            orders: HashMap::from([(42, vec![101, 102, 103, 104, 105])]),
        }
    }

    #[test]
    fn returns_the_requested_page() {
        let got = page_of_orders(&store(), "customer=42&page=2&per_page=2");
        assert_eq!(got, Ok(vec![103, 104]));
    }

    #[test]
    fn page_and_per_page_have_defaults() {
        let got = page_of_orders(&store(), "customer=42");
        assert_eq!(got, Ok(vec![101, 102, 103, 104, 105]));
    }

    #[test]
    fn a_missing_customer_is_reported_by_name() {
        let got = page_of_orders(&store(), "page=2");
        assert_eq!(got, Err(RequestError::Missing("customer")));
    }

    #[test]
    fn a_malformed_customer_names_the_customer_field() {
        let err = page_of_orders(&store(), "customer=4x2").unwrap_err();
        assert!(
            matches!(&err, RequestError::BadNumber { field: "customer", source }
                if *source.kind() == IntErrorKind::InvalidDigit),
            "expected BadNumber for `customer` keeping the parse error, got {err:?}"
        );
    }

    #[test]
    fn a_malformed_page_names_the_page_field() {
        let err = page_of_orders(&store(), "customer=42&page=two").unwrap_err();
        assert!(
            matches!(&err, RequestError::BadNumber { field: "page", .. }),
            "expected BadNumber for `page`, got {err:?}"
        );
    }

    #[test]
    fn page_zero_is_out_of_range_not_a_panic() {
        let got = page_of_orders(&store(), "customer=42&page=0");
        assert_eq!(got, Err(RequestError::OutOfRange("page")));
    }

    #[test]
    fn a_store_outage_keeps_the_store_error() {
        let down = Store {
            up: false,
            ..store()
        };
        let got = page_of_orders(&down, "customer=42");
        assert_eq!(got, Err(RequestError::Store(StoreError::Unavailable)));
    }

    #[test]
    fn an_unknown_customer_is_the_stores_answer() {
        let got = page_of_orders(&store(), "customer=7");
        assert_eq!(
            got,
            Err(RequestError::Store(StoreError::UnknownCustomer(7)))
        );
    }
lints: [clippy::unwrap_used]
hints:
  - "Read the note under the error: `?` calls `From::from`. A `StoreError` becomes `RequestError::Store` the same way at every call site, so `From` is the right tool for that one."
  - "A `From<ParseIntError>` impl cannot know whether `customer` or `page` failed. Convert those with `map_err` where the field name is in scope; a helper returning `Result<Option<T>, RequestError>` keeps each parameter to one line."
  - "`page - 1` panics when `page` is 0. `checked_sub` returns `None` instead, and `ok_or` turns that into the error."
time_limit_ms: 3000
```

```exercise
id: inventory-without-unwrap
title: "Make it idiomatic: an inventory that checks once and never panics on input"
prompt: |
  This inventory is a faithful port of a Python class: every lookup is guarded by a `contains_key`
  or `is_none()` check and then unwrapped. It works, and every test passes. The reviewer asks you to
  fuse each check with its use, so that the proof a value exists and the code that uses it cannot
  drift apart: turn absence into the error with `ok_or`/`ok_or_else` and `?`, use the standard
  library's checked arithmetic instead of compare-then-subtract, and use `let … else` where you need
  an early return. One lookup is not about input at all. If it cannot fail, say why in an `expect`
  message written the way the standard library recommends.

  Done when the tests still pass, clippy is quiet with `unwrap_used` and `manual_let_else` added,
  and no `contains_key` or `is_some()`/`is_none()` check is left.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;

    #[derive(Debug, PartialEq, Eq)]
    pub enum ReserveError {
        UnknownSku(String),
        Insufficient {
            sku: String,
            available: u32,
            requested: u32,
        },
        UnknownHold(u64),
    }

    struct Hold {
        id: u64,
        sku: String,
        quantity: u32,
    }

    pub struct Inventory {
        stock: HashMap<String, u32>,
        holds: Vec<Hold>,
        next_id: u64,
    }

    impl Inventory {
        pub fn new(stock: &[(&str, u32)]) -> Self {
            let mut map = HashMap::new();
            for (sku, units) in stock {
                map.insert(sku.to_string(), *units);
            }
            Inventory {
                stock: map,
                holds: Vec::new(),
                next_id: 1,
            }
        }

        /// Units on hand, or `None` if this inventory has never stocked `sku`.
        pub fn available(&self, sku: &str) -> Option<u32> {
            if self.stock.contains_key(sku) {
                Some(*self.stock.get(sku).unwrap())
            } else {
                None
            }
        }

        /// Takes `quantity` units out of stock and returns the hold's id.
        pub fn reserve(&mut self, sku: &str, quantity: u32) -> Result<u64, ReserveError> {
            if !self.stock.contains_key(sku) {
                return Err(ReserveError::UnknownSku(sku.to_string()));
            }
            let on_hand = self.stock.get_mut(sku).unwrap();
            if *on_hand < quantity {
                return Err(ReserveError::Insufficient {
                    sku: sku.to_string(),
                    available: *on_hand,
                    requested: quantity,
                });
            }
            *on_hand -= quantity;
            let id = self.next_id;
            self.next_id += 1;
            self.holds.push(Hold {
                id,
                sku: sku.to_string(),
                quantity,
            });
            Ok(id)
        }

        /// Cancels a hold and puts its units back in stock.
        pub fn release(&mut self, hold_id: u64) -> Result<(), ReserveError> {
            let position = self.holds.iter().position(|h| h.id == hold_id);
            if position.is_none() {
                return Err(ReserveError::UnknownHold(hold_id));
            }
            let hold = self.holds.swap_remove(position.unwrap());
            let on_hand = self.stock.get_mut(&hold.sku).unwrap();
            *on_hand += hold.quantity;
            Ok(())
        }
    }
test_file:
  rust: |
    use exercise::*;

    fn shop() -> Inventory {
        Inventory::new(&[("mug", 5), ("lamp", 1)])
    }

    #[test]
    fn reserving_takes_units_out_of_stock() {
        let mut inv = shop();
        assert!(inv.reserve("mug", 3).is_ok());
        assert_eq!(inv.available("mug"), Some(2));
    }

    #[test]
    fn an_unknown_sku_is_an_error_not_a_panic() {
        let mut inv = shop();
        assert_eq!(
            inv.reserve("hat", 1),
            Err(ReserveError::UnknownSku("hat".to_string()))
        );
    }

    #[test]
    fn asking_for_too_much_reports_both_numbers_and_takes_nothing() {
        let mut inv = shop();
        assert_eq!(
            inv.reserve("mug", 9),
            Err(ReserveError::Insufficient {
                sku: "mug".to_string(),
                available: 5,
                requested: 9,
            })
        );
        assert_eq!(inv.available("mug"), Some(5));
    }

    #[test]
    fn releasing_a_hold_puts_its_units_back() {
        let mut inv = shop();
        let id = inv.reserve("mug", 3).unwrap();
        assert_eq!(inv.release(id), Ok(()));
        assert_eq!(inv.available("mug"), Some(5));
    }

    #[test]
    fn releasing_the_same_hold_twice_is_an_error() {
        let mut inv = shop();
        let id = inv.reserve("lamp", 1).unwrap();
        assert_eq!(inv.release(id), Ok(()));
        assert_eq!(inv.release(id), Err(ReserveError::UnknownHold(id)));
        assert_eq!(inv.available("lamp"), Some(1));
    }

    #[test]
    fn sold_out_and_never_stocked_are_different_answers() {
        let mut inv = shop();
        assert!(inv.reserve("lamp", 1).is_ok());
        assert_eq!(inv.available("lamp"), Some(0));
        assert_eq!(inv.available("hat"), None);
    }
lints: [clippy::unwrap_used, clippy::manual_let_else]
forbid:
  - pattern: '\bcontains_key\b'
    message: "Look the key up once: `get` and `get_mut` already say whether it is there."
  - pattern: '\.is_(?:some|none)\(\)'
    message: "Checking `is_some()` or `is_none()` and then unwrapping splits the proof from the use. Let the `Option` carry it."
hints:
  - "`self.stock.get_mut(sku)` already answers \"is it stocked?\". Turn its `None` into `UnknownSku` with `ok_or_else` and `?`."
  - "`on_hand.checked_sub(quantity)` is `None` exactly when stock is too low. `let Some(left) = … else { return Err(…) };` keeps `*on_hand` in scope for the error."
  - "In `release`, can a hold's sku be missing from `stock`? Only `reserve` creates holds, and nothing removes a sku. That is an invariant, not an input: `expect(\"… should …\")`."
time_limit_ms: 3000
```

## Senior signals

- You can write out what `?` expands to, `return Err(From::from(e))`, and you treat each `From` impl on an error type as public, global, invisible API.
- You implement `From` for conversions that need nothing from the call site, and convert with `map_err` where the call site knows the file, the field or the line.
- You choose `Option` when absence is an answer and `Result` when the caller needs a reason, and you reach for `Result<Option<T>, E>` and `transpose` for "optional but must be valid".
- You decide whether to panic by asking who fixes the bug: this code's author panics, anyone else gets a `Result`.
- You can say what a panic does at run time: hook, unwind, thread boundary, poisoned locks, a `JoinError` in Tokio, exit status 101, and none of it under `panic = "abort"`.
- You know `catch_unwind` costs microseconds against a nanosecond `Err` and belongs at FFI, runtime and test boundaries only.
- You can defend a lint policy (`unwrap_used` on, `expect` with a "should" message allowed, `allow-unwrap-in-tests`) and say what no lint catches, such as indexing a `HashMap`.

## Check yourself

```quiz
- q: |-
    What happens when you build this?

    ```rust
    #[derive(Debug)]
    pub enum AppError {
        Parse(std::num::ParseIntError),
    }

    pub fn port(s: &str) -> Result<u16, AppError> {
        let p = s.parse::<u16>()?;
        Ok(p)
    }
    ```
  options: ["It compiles: `?` wraps the error in the only variant that fits", "It fails: `?` needs `From<ParseIntError>` for `AppError`", "It compiles, then panics on input that is not a number", "It fails: `?` works only in functions that return `Option`"]
  answer: 1
  explanation: >-
    The try propagation expression returns Err(From::from(e)), so it needs a From<ParseIntError> impl for AppError, and rustc reports E0277 with the note that `?` performs a conversion using the From trait. The compiler never picks a variant by its field type; that is what writing the From impl, or map_err(AppError::Parse), decides. Nothing here panics, and `?` works on Result in a function returning Result.
- q: |-
    What does this print?

    ```rust
    #[tokio::main(flavor = "current_thread")]
    async fn main() {
        let a = tokio::spawn(async {
            let v: Vec<u8> = Vec::new();
            v[0]
        });
        let b = tokio::spawn(async { 7 });
        println!("{}", b.await.unwrap());
        println!("{}", a.await.is_err());
    }
    ```
  options: ["`7`, then `true`, with the panic message on stderr", "Nothing: the process exits with status 101 at the panic", "`7`, then main itself panics when it awaits the first task", "It does not compile, because indexing an empty Vec is rejected"]
  answer: 0
  explanation: >-
    Tokio catches a panic inside a spawned task, so the runtime keeps running, the other task completes, and awaiting the panicked task's handle gives a JoinError whose is_panic() is true. The panic hook still prints its message to stderr. Exit status 101 is what an uncaught panic in main does; it would happen here only if main unwrapped a.await. Indexing is checked at run time, not compile time.
- q: |-
    Reviewing this function, which line do you ask to change first?

    ```rust
    pub fn settings(env: &HashMap<String, String>) -> Result<Settings, SettingsError> {
        let url = env.get("DATABASE_URL").ok_or(SettingsError::Missing("DATABASE_URL"))?;
        let pool = env.get("POOL_SIZE").map_or(Ok(10), |v| v.parse())?;
        let workers = std::thread::available_parallelism()
            .unwrap_or(const { NonZeroUsize::new(1).unwrap() });
        let timeout = Duration::from_secs(env["TIMEOUT_SECS"].parse()?);
        Ok(Settings { url: url.clone(), pool, workers, timeout })
    }
    ```
  options: ["The `ok_or`, which should be `ok_or_else` to avoid building the error", "The `map_or(Ok(10), ...)`, which should be a `match` for clarity", "The `const` unwrap, which panics if the CPU count is unknown", "The `env[\"TIMEOUT_SECS\"]`, which panics when the variable is unset"]
  answer: 3
  explanation: >-
    Indexing a HashMap panics on a missing key, so an unset environment variable crashes a function whose signature promises a Result; it should be get(...).ok_or(...)? like the first line. None of clippy's unwrap_used, expect_used, panic or indexing_slicing flags it. Building Missing("DATABASE_URL") costs nothing, so ok_or is right; map_or(Ok(10), ...) is a fine one-liner; and the const block is evaluated at compile time, where NonZeroUsize::new(1) is always Some.
- q: >-
    A service is built with panic = "abort" in its release profile. A teammate wraps every request handler in std::panic::catch_unwind so that a panicking handler returns a 500. What happens in production when a handler panics?
  options: ["The handler returns a 500 and the process keeps serving", "The panic hook prints, then the whole process aborts", "catch_unwind turns the abort back into an unwind for the handler", "The build fails, because catch_unwind needs the unwind strategy"]
  answer: 1
  explanation: >-
    catch_unwind only catches unwinding panics. Under the abort strategy the hook runs and the process ends with SIGABRT (status 134 in a shell), so every in-flight request on the instance fails. It compiles either way, which is the trap: the same code behaves differently under the test harness, which always unwinds. Panics in handlers should be bugs fixed at the source, with errors returned as Result.
- q: >-
    A query parameter `limit` is optional, but `limit=abc` must be rejected with an error that names the parameter. Which return type for the helper that reads it lets callers write the least code?
  options: ["`Option<Result<u32, QueryError>>`, mapping the parse over the lookup", "`Result<Option<u32>, QueryError>`, transposing the mapped parse", "`Option<u32>`, using `.ok()` so a bad value counts as missing", "`Result<u32, QueryError>`, with the default built into the helper"]
  answer: 1
  explanation: >-
    With Result<Option<u32>, QueryError> a caller writes helper(...)?.unwrap_or(50): the error propagates and the absence stays a plain Option to default. Option<Result<...>> pushes transpose onto every caller. Using .ok() turns limit=abc into "not set", which is the silent failure the requirement forbids, and baking the default into the helper stops callers choosing different defaults.
- q: >-
    A test returns Result<(), Box<dyn Error>> and uses `?` on a parse; a second, identical test calls .unwrap() instead. Both fail on the same bad input. How do their failure reports differ?
  options: ["Both report the error and the line where it occurred", "Only the unwrap test reports the file, line and column", "Only the `?` test reports the error's value and its type", "Only the `?` test reports the line; unwrap reports a std line"]
  answer: 1
  explanation: >-
    A test that returns Err prints `Error:` with the error's Debug output and no location, because a returned value carries none. unwrap is #[track_caller], so its panic message names the test's own file, line and column, plus the same Debug output. That is why clippy offers allow-unwrap-in-tests: in tests, a panic is the better failure report.
```
