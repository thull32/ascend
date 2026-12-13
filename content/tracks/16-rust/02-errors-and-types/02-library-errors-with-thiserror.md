---
slug: library-errors-with-thiserror
title: "Library errors with thiserror: variants a caller can act on"
description: Design a library's error type the way well-regarded crates do, with variants shaped by what the caller can do, thiserror's derive traced to the code it writes, Display and source() conventions, #[non_exhaustive] and the semver it buys, and dependency types kept out of the public API.
minutes: 50
difficulty: hard
tags: [rust, errors, thiserror, api-design, semver, languages]
---
The order importer from [the previous lesson](/learn/rust/errors-and-types/errors-as-values) has grown. It now checks every SKU against a catalogue file before accepting a line. Here is the Python it started from:

```python
import json


def import_orders(export_path, catalogue_path):
    with open(catalogue_path) as f:
        known = set(json.load(f))
    orders = []
    with open(export_path) as f:
        for line in f.read().splitlines()[1:]:
            sku, quantity = line.split(",")
            if sku not in known:
                raise ValueError(f"unknown sku {sku}")
            orders.append((sku, int(quantity)))
    return orders
```

Its callers catch `FileNotFoundError`, `json.JSONDecodeError` and `ValueError`: the exceptions are named after the code that raised them. Lesson 1 ended by writing `Display` and `Error` for `LineError` by hand, fifteen lines of boilerplate. Once you discover `thiserror`, which writes those lines for you, the Python translates into this in an afternoon:

```rust
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("parse error: {0}")]
    Parse(#[from] ParseIntError),
    #[error("{0}")]
    Other(String),
}

#[derive(Debug)]
pub struct OrderLine {
    pub sku: String,
    pub quantity: u32,
}

pub fn import(export: &Path, catalogue: &Path) -> Result<Vec<OrderLine>, Error> {
    let known: HashSet<String> = serde_json::from_str(&fs::read_to_string(catalogue)?)?;
    let text = fs::read_to_string(export)?;
    let mut orders = Vec::new();
    for line in text.lines().skip(1) {
        let Some((sku, quantity)) = line.split_once(',') else {
            return Err(Error::Other(format!("bad line: {line}")));
        };
        if !known.contains(sku) {
            return Err(Error::Other(format!("unknown sku {sku}")));
        }
        let quantity = quantity.trim().parse()?;
        orders.push(OrderLine {
            sku: sku.to_string(),
            quantity,
        });
    }
    Ok(orders)
}
```

Every `?` compiles, because every source error has a `#[from]`. The caller is a nightly job runner. Here is what its log shows for three failures: the export has not landed yet, the catalogue path in its configuration has a typo, and line 3 of the export says `two` (its logger prints each error followed by its `source()` chain):

```text
io error: No such file or directory (os error 2): No such file or directory (os error 2)
io error: No such file or directory (os error 2): No such file or directory (os error 2)
parse error: invalid digit found in string: invalid digit found in string
```

A reviewer who maintains a published crate leaves four comments.

1. **The variants say where the error came from, not what the caller can do.** The job runner has three moves: retry later when the export has not arrived, quarantine the file and tell the partner when its content is bad, and page someone when its own catalogue is broken. `Io` means "retry" for one file and "page" for the other, and the first two log lines are identical. `Parse` and `Other` both mean "quarantine", and `Other` can only be told apart by its text.
2. **Each message repeats its source.** `"io error: {0}"` prints the `io::Error` inside the message, and the same error is also returned by `source()`, so anything that walks the chain prints it twice. Meanwhile the facts only `import` knows (which file, which line) are in none of the messages.
3. **`#[from]` on every source type.** As lesson 1 put it, a `From` impl is global, invisible and public. Here it is also the reason the path is missing: `?` converted the error before any code that knew the path could see it.
4. **`serde_json::Error` is in a public variant, and nothing is `#[non_exhaustive]`.** `serde_json` is now part of this crate's API, and adding a fifth variant will be a breaking change.

## What `#[derive(Error)]` writes, and what it does not

`thiserror` is a derive macro for the standard library's `Error` trait. Here are lesson 1's `LineError` and `ImportError`, derived (thiserror 2.0.21):

```rust
use std::io::{self, BufRead};
use std::num::ParseIntError;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum LineError {
    #[error("expected 3 fields, found {0}")]
    FieldCount(usize),
    #[error("invalid quantity")]
    Quantity(#[source] ParseIntError),
    #[error("invalid price")]
    Price(#[source] ParseIntError),
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("could not read export")]
    Read(#[from] io::Error),
    #[error("export has no header row")]
    MissingHeader,
    #[error("line {number} is invalid")]
    Line { number: usize, source: LineError },
}

pub fn count_lines(export: impl BufRead) -> Result<usize, ImportError> {
    let mut lines = export.lines();
    lines.next().ok_or(ImportError::MissingHeader)??; // the second `?` uses From<io::Error>
    let mut n = 0;
    for line in lines {
        line?;
        n += 1;
    }
    Ok(n)
}
```

What the derive produces for `ImportError`, printed by `rustc -Zunpretty=expanded` (the output `cargo expand` shows; trimmed of attributes and `use` lines, and reflowed):

```text
impl ::thiserror::__private21::Error for ImportError {
    fn source(&self) -> ::core::option::Option<&(dyn ::thiserror::__private21::Error + 'static)> {
        use ::thiserror::__private21::AsDynError as _;
        match self {
            ImportError::Read { 0: source, .. } =>
                ::core::option::Option::Some(source.as_dyn_error()),
            ImportError::MissingHeader { .. } => ::core::option::Option::None,
            ImportError::Line { source: source, .. } =>
                ::core::option::Option::Some(source.as_dyn_error()),
        }
    }
}
impl ::core::fmt::Display for ImportError {
    fn fmt(&self, __formatter: &mut ::core::fmt::Formatter) -> ::core::fmt::Result {
        match self {
            ImportError::Read(_0) => __formatter.write_str("could not read export"),
            ImportError::MissingHeader {} => __formatter.write_str("export has no header row"),
            ImportError::Line { number, source } =>
                match (number.as_display(),) {
                    (__display_number,) =>
                        __formatter.write_fmt(format_args!("line {0} is invalid", __display_number)),
                },
        }
    }
}
impl ::core::convert::From<io::Error> for ImportError {
    fn from(source: io::Error) -> Self { ImportError::Read { 0: source } }
}
```

Four rules produce that code, and they are the whole of the derive:

| You write | thiserror generates |
|---|---|
| `#[error("line {number} is invalid")]` on a variant | That variant's arm of `Display`. `{number}` and `{0}` name fields; extra arguments name fields with a leading dot, as in `.path.display()` |
| A field named `source`, or any field marked `#[source]` | That variant's arm of `Error::source()`; variants without one return `None` |
| `#[from]` on a field | `impl From<FieldType> for YourError`, and the field becomes the `source` too |
| `#[error(transparent)]` | `Display` and `source()` forwarded to the single field, adding no message of its own |

`__private21::Error` is a hidden re-export of `core::error::Error`, the same trait as `std::error::Error`. So nothing in your public API mentions thiserror: the README says it "deliberately does not appear in your public API", and that switching between hand-written impls and thiserror "is not a breaking change". Callers cannot tell which you used, and you can change your mind in a patch release.

The derive also refuses one shape, and the refusal is a design rule in disguise. Try to keep the path and convert with `#[from]` at the same time:

```rust fails
use std::io;
use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("could not read export {}", .path.display())]
    ExportUnavailable {
        path: PathBuf,
        #[from]
        source: io::Error,
    },
}
```

```text
error: deriving From requires no fields other than source and backtrace
 --> src/lib.rs:9:9
  |
9 |         #[from]
  |         ^^^^^^^
```

A `From` impl receives only the source error, so it has nowhere to get a path from. When a variant carries context, it is built with `map_err` at the call site that has the context, which is exactly the rule lesson 1 reached for hand-written `From`.

## Shape the variants by what the caller can do

Here is the importer as a maintainer would write it. Each variant is one thing the caller can do, and each doc comment says which:

```rust
/// Why an import failed, grouped by what the caller can do about it.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ImportError {
    /// The export could not be read. Usually transient (it has not landed yet,
    /// a mount hiccuped), so trying again later may succeed.
    #[error("could not read export {}", .path.display())]
    ExportUnavailable { path: PathBuf, source: io::Error },

    /// The export is not valid. Retrying cannot help: quarantine the file and
    /// tell whoever produced it.
    #[error("export {} rejected at line {line}", .path.display())]
    ExportRejected {
        path: PathBuf,
        line: usize,
        source: LineError,
    },

    /// The catalogue is the caller's own configuration, and it is broken.
    #[error("could not load catalogue {}", .path.display())]
    BadCatalogue {
        path: PathBuf,
        source: Box<dyn Error + Send + Sync>,
    },
}

/// What is wrong with one line of an export.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LineError {
    #[error("expected `sku,quantity`")]
    Shape,
    #[error("invalid quantity")]
    Quantity(#[source] ParseIntError),
    #[error("unknown sku `{0}`")]
    UnknownSku(String),
}
```

```rust
pub fn import(export: &Path, catalogue: &Path) -> Result<Vec<OrderLine>, ImportError> {
    let known = load_catalogue(catalogue).map_err(|source| ImportError::BadCatalogue {
        path: catalogue.to_path_buf(),
        source,
    })?;
    let text = fs::read_to_string(export).map_err(|source| ImportError::ExportUnavailable {
        path: export.to_path_buf(),
        source,
    })?;
    text.lines()
        .enumerate()
        .skip(1)
        .map(|(i, line)| {
            parse_line(line, &known).map_err(|source| ImportError::ExportRejected {
                path: export.to_path_buf(),
                line: i + 1,
                source,
            })
        })
        .collect()
}

fn load_catalogue(path: &Path) -> Result<HashSet<String>, Box<dyn Error + Send + Sync>> {
    Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
}
```

The caller now branches on the type, not on text:

```rust
/// The caller: a nightly job runner.
fn run(export: &Path, catalogue: &Path) {
    match import(export, catalogue) {
        Ok(orders) => println!("imported {} orders", orders.len()),
        Err(e @ ImportError::ExportUnavailable { .. }) => {
            println!("retry in 10 min: {}", report(&e));
        }
        Err(e @ ImportError::ExportRejected { .. }) => {
            println!("quarantined: {}", report(&e));
        }
        Err(e) => println!("paging on-call: {}", report(&e)),
    }
}

/// Every message in the chain, outermost first.
fn report(err: &dyn Error) -> String {
    std::iter::successors(Some(err), |&e| e.source())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
}
```

The same three failures as before, plus a catalogue that is not valid JSON:

```text
retry in 10 min: could not read export /tmp/idiom-demo/2026-12-02.csv: No such file or directory (os error 2)
paging on-call: could not load catalogue /tmp/idiom-demo/catalog.json: No such file or directory (os error 2)
paging on-call: could not load catalogue /tmp/idiom-demo/broken.json: EOF while parsing a list at line 1 column 13
quarantined: export /tmp/idiom-demo/2026-12-01.csv rejected at line 3: invalid quantity: invalid digit found in string
```

The design method is a table you can fill in before writing the enum. List every failure, then the caller's move for it, and let the second column pick the variants:

| Failure | Origin | Caller's move | Variant |
|---|---|---|---|
| Export file missing or unreadable | `io::Error` | Retry later | `ExportUnavailable` |
| Line without a comma | our check | Quarantine the export | `ExportRejected { source: Shape }` |
| `two` as a quantity | `ParseIntError` | Quarantine the export | `ExportRejected { source: Quantity(..) }` |
| SKU not in the catalogue | our check | Quarantine the export | `ExportRejected { source: UnknownSku(..) }` |
| Catalogue missing | `io::Error` | Fix the configuration | `BadCatalogue` |
| Catalogue not valid JSON | `serde_json::Error` | Fix the configuration | `BadCatalogue` |

Two `io::Error`s land in different variants, and three different origins land in one. The finer reason (which field of which line) is still there for the human who opens the quarantined file: it sits one level down, in `LineError`, where it costs the job runner nothing to ignore.

This app's own `AppError` (`crates/core/src/error.rs`) states the rule in its module comment: its variants are "*semantic* (what went wrong for the caller), not *mechanical* (which library failed)". [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) reads that type in detail, and the lesson on [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary) maps it to HTTP.

## `Display` and the `source()` chain

Trace `report` on the quarantined error, one call of the closure at a time:

| Step | Error | `to_string()` | `source()` returns |
|---|---|---|---|
| 1 | `ImportError::ExportRejected` | `export /tmp/…/2026-12-01.csv rejected at line 3` | the `LineError` |
| 2 | `LineError::Quantity` | `invalid quantity` | the `ParseIntError` |
| 3 | `ParseIntError` | `invalid digit found in string` | `None`: the iterator ends |

Each layer says what *it* knows and nothing else. The standard library's `Error` documentation states the rule exactly: an error that wraps another should either return it from `source()` or render it in its `Display`, "but not both". Do both, and the habit's doubled log lines are the result. Do neither (a `map_err(|_| …)`), and the cause is gone; clippy's `map_err_ignore` (restriction) finds those.

The wording conventions are written down twice. The `Error` trait's documentation says error messages are "typically concise lowercase sentences without trailing punctuation", with `"invalid digit found in string"` as its example. The Rust API Guidelines' C-GOOD-ERR says the same of the `Display` representation ("lowercase without trailing punctuation, and typically concise") and lists examples such as "unexpected end of file" and "invalid IP address syntax". The reason is mechanical: messages are concatenated with `": "` by whoever walks the chain, so a capital letter or a full stop lands in the middle of a sentence.

Walking the chain is the reporter's job, not the error's. `Error::sources()`, the iterator over the chain, is still nightly-only on Rust 1.98, which is why `report` builds one from `std::iter::successors`. In an application, `anyhow` prints the whole chain with `{:#}`, as the next lesson shows.

## One error type per crate, or per operation: what real crates chose

There is no single answer in the ecosystem, and the four crates below are worth knowing because each made a different trade (versions read: Rust 1.98.1 std, reqwest 0.13.5, serde_json 1.0.157, sqlx-core 0.9.1; sizes measured with `size_of` on x86-64 where noted):

| Crate | Shape | How a caller branches | What it costs |
|---|---|---|---|
| `std::io::Error` | Opaque struct; private representation | `e.kind()` returns `ErrorKind`, a `#[non_exhaustive]` enum of 42 variants | Coarse: "which file" is never in the error, so every caller must add it. 8 bytes (measured) |
| `reqwest::Error` | Opaque struct around a `Box` holding a private `Kind`, the URL and an optional `Box<dyn Error + Send + Sync>` source | Predicates: `is_timeout()`, `is_connect()`, `is_status()`, `status()` | Callers can ask only the questions the maintainers thought of; hyper's error types never appear in reqwest's API |
| `serde_json::Error` | Opaque struct around `Box<ErrorImpl>` | `line()`, `column()`, `classify()` returning `Category` (`Io`, `Syntax`, `Data`, `Eof`) | Small and stable; the boxing keeps it one pointer, 8 bytes (measured) |
| `sqlx::Error` | Public enum, `#[non_exhaustive]`, 21 variants (one behind the `migrate` feature), derived with thiserror | `match` on variants; `Database(Box<dyn DatabaseError>)` has its own `kind()` (`UniqueViolation`, `ForeignKeyViolation`, …) | Every variant's fields are public API forever; driver errors are boxed so the enum does not depend on Postgres or MySQL crates |

The pattern under all four: **the public surface is the set of decisions a caller makes, and the representation is private.** `io::Error` and `serde_json::Error` are structs because every failure shares the same context and differs only in kind. `sqlx::Error` is an enum because its failures carry different data a caller uses (`RowNotFound` has none, `ColumnDecode` has an index and a source), and even sqlx boxes the parts it does not want to promise.

So a **struct beats an enum** when every failure needs the same context (a path, a line, a position), when the failure set is large or still moving, or when the crate is published at 1.0 and wants room to change its internals. An enum wins when the variants carry different, useful data and the set is small and stable, and when callers really do `match`: an enum whose callers only ever print it is ceremony.

The second question is **how many types**. The API Guidelines' C-GOOD-ERR asks for "a meaningful error type specific to your crate or to the individual function". Sabrina Jewson's essay [Modular Errors in Rust](https://sabrinajewson.org/blog/errors) (2023) argues for the second: error types belong next to their "unit of fallibility", the smallest operation that can fail, so that a function's signature tells the caller exactly which failures are possible. The cost is more types; the benefit is that `parse_line` cannot return `ExportUnavailable`, so nobody writes an arm for it. The importer above does this at two levels: `LineError` for a line and `ImportError` for an import.

## `#[non_exhaustive]` and what an error enum promises

A public enum promises its exact variant list. Outside the defining crate, `#[non_exhaustive]` withdraws that promise and makes every `match` carry a wildcard. The standard library's `ErrorKind` shows what a downstream crate sees:

```rust fails
use std::io::ErrorKind;

pub fn retryable(kind: ErrorKind) -> bool {
    match kind {
        ErrorKind::Interrupted | ErrorKind::TimedOut | ErrorKind::WouldBlock => true,
        ErrorKind::NotFound | ErrorKind::PermissionDenied => false,
    }
}
```

```text
error[E0004]: non-exhaustive patterns: `_` not covered
 --> src/lib.rs:4:11
  |
4 |     match kind {
  |           ^^^^ pattern `_` not covered
  |
note: `ErrorKind` defined here
 --> /rustc/48a229ceaefd4985c50990b14116b6d856af0985/library/core/src/io/error.rs:753:0
  = note: the matched value is of type `ErrorKind`
  = note: `ErrorKind` is marked as non-exhaustive, so a wildcard `_` is necessary to match exhaustively
```

Inside the defining crate the attribute does nothing, so your own exhaustive matches keep their compile-time check. What each change to a public error type costs, per the Cargo Book's "SemVer Compatibility" chapter:

| Change | Without `#[non_exhaustive]` | With it |
|---|---|---|
| Add a variant | Major ("adding new enum variants (without `non_exhaustive`)") | Minor |
| Add a field to a struct variant | Major ("adding new fields to an enum variant") | Minor, if the *variant* is `#[non_exhaustive]` (callers must then match it with `..` and cannot construct it) |
| Add the attribute to an enum that has shipped | Major ("adding `non_exhaustive` to an existing enum, variant, or struct with no private fields") | n/a |
| Change a variant's source type, or remove a `From` impl | Major | Major |
| Change the `Display` text | Not a semver change, but breaks every caller that matched on the string | Same |
| Switch between thiserror and hand-written impls | No change | No change |

The third row is why the attribute goes on the day the enum is written: it cannot be added later without a major release. The Cargo Book's mitigation for the second row offers an alternative too: make the variant hold a struct whose fields you control.

## Keeping a dependency's error type out of your API

A public variant holding `serde_json::Error`, or a `#[from] serde_json::Error`, puts serde_json in your public API. The API Guidelines' C-STABLE says a crate "cannot be stable (>=1.0.0) without all of its public dependencies being stable", and its example is this exact case: a private enum holding `other_crate::Error` is fine, and a `From<other_crate::Error>` impl on the public error type puts `other_crate` into your API (the guideline's comment is "Oh no!"). The practical consequence: when serde_json releases a major version, upgrading it is a major release of your crate, and a downstream crate that depends on a different major version of serde_json gets a type mismatch between two types that print the same name. Aleksey Kladov's essay [Study of std::io::Error](https://matklad.github.io/2020/10/15/study-of-std-io-error.html) (2020) names this as the first problem of the "kitchen-sink enum".

Three ways to keep it out, in order of how much the caller learns:

1. **Box the source.** `BadCatalogue { source: Box<dyn Error + Send + Sync> }` above: the caller can print it and walk it, and could downcast it, but your signature promises no type. Right when the caller's move does not depend on the cause.
2. **An opaque struct with accessors.** The README's pattern: a public struct forwarding to a private enum, with methods for the questions callers are allowed to ask.
3. **A kind enum.** `io::Error` and sqlx's `DatabaseError::kind()`: a `#[non_exhaustive]` enum of fieldless kinds, returned by a method, with the payload private.

The second, written for the catalogue:

```rust
use std::collections::HashSet;
use std::path::Path;
use std::{fs, io};

/// The catalogue could not be loaded. Opaque: which parser reads it is our business.
#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct CatalogueError(#[from] Repr);

#[derive(Debug, thiserror::Error)]
enum Repr {
    #[error("could not read catalogue")]
    Read(#[from] io::Error),
    #[error("catalogue is not a JSON list of skus")]
    Parse(#[from] serde_json::Error),
}

impl CatalogueError {
    /// True when the file does not exist, as opposed to existing and being unreadable.
    pub fn is_not_found(&self) -> bool {
        matches!(&self.0, Repr::Read(e) if e.kind() == io::ErrorKind::NotFound)
    }

    /// The 1-based line of a syntax or data error, if that is what went wrong.
    pub fn line(&self) -> Option<usize> {
        match &self.0 {
            Repr::Parse(e) => Some(e.line()),
            Repr::Read(_) => None,
        }
    }
}

pub fn load_catalogue(path: &Path) -> Result<HashSet<String>, CatalogueError> {
    fn load(path: &Path) -> Result<HashSet<String>, Repr> {
        Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
    }
    Ok(load(path)?)
}
```

The `From` impls on the private `Repr` are invisible outside the crate; the only public conversion is `From<Repr>`, which no one else can call. Swapping serde_json for another parser, or adding a `Repr` variant, is now a patch release.

### `Send + Sync + 'static`

The API Guidelines' C-GOOD-ERR also asks that error types be `Send` and `Sync`, and notes that "`Error + Send + Sync + 'static`" is typically the most useful for callers, the `'static` being what lets `downcast_ref` work. Downstream code relies on them without saying so: `anyhow::Error`, `Box<dyn Error + Send + Sync>` and `io::Error::other` require all three, and an error returned from a `tokio::spawn`ed task must be `Send + 'static`. An error that holds an `Rc` to save a clone breaks the caller, not the library:

```rust fails
use std::rc::Rc;

#[derive(Debug, thiserror::Error)]
#[error("unknown sku `{sku}`")]
pub struct UnknownSku {
    sku: Rc<str>, // shared with the catalogue, to save a clone
}

pub fn check(sku: &Rc<str>) -> Result<(), UnknownSku> {
    Err(UnknownSku { sku: Rc::clone(sku) })
}

// Downstream, in an application:
pub fn check_all(skus: &[Rc<str>]) -> anyhow::Result<()> {
    for sku in skus {
        check(sku)?;
    }
    Ok(())
}
```

```text
error[E0277]: `?` couldn't convert the error: `Rc<str>: Send` is not satisfied
  --> src/lib.rs:16:19
   |
14 | pub fn check_all(skus: &[Rc<str>]) -> anyhow::Result<()> {
   |                                       ------------------ required `Rc<str>: Send` because of this
15 |     for sku in skus {
16 |         check(sku)?;
   |         ----------^ `Rc<str>` cannot be sent between threads safely
   |         |
   |         this can't be annotated with `?` because it has type `Result<_, UnknownSku>`
   |
   = help: within `UnknownSku`, the trait `Send` is not implemented for `Rc<str>`
   = note: the question mark operation (`?`) implicitly performs a conversion on the error value using the `From` trait
note: required because it appears within the type `UnknownSku`
  --> src/lib.rs:5:12
   |
 5 | pub struct UnknownSku {
   |            ^^^^^^^^^^
   = note: required for `anyhow::Error` to implement `From<UnknownSku>`
```

(A second, identical error follows for `Sync`.) The same holds for `'static`: an error that borrows from the input, `UnknownSku<'a> { sku: &'a str }`, cannot be boxed into `dyn Error + 'static` or returned past the buffer it borrows. Errors own their data. The copy costs an allocation on the failure path only, which is the path that can afford it.

## What the community settled on, and where it still argues

Settled, and written down: implement `std::error::Error`, be `Send + Sync + 'static`, never use `()` as an error type, and write lowercase `Display` messages without trailing punctuation (API Guidelines, C-GOOD-ERR); keep public dependencies' types out of your API until you are willing to tie your semver to theirs (C-STABLE); and wrap or render a source, not both (`std::error::Error`). In practice thiserror is the default derive; sqlx, for one, derives its 21-variant enum with it, and this app's `AppError` does too. Its own README draws the line this module follows: thiserror for library-like code that designs dedicated error types, `anyhow` for application-like code that does not care which error type it returns.

Four disagreements are live.

**thiserror or hand-written impls.** Jewson, in the essay above: "Personally, I would never use this for a library crate since it's really not that many lines of code saved for a whole extra dependency." The cost is compile time, measured here with `cargo build -j 4` from clean on a 32-thread Ryzen 9 9950X3D under WSL2 (Rust 1.98.1): a tiny crate with a hand-written `LineError` built in 0.09 s; the same crate deriving it with thiserror took 1.8 s, nearly all of it compiling `syn`, `quote` and `proc-macro2`. In a crate that already derives serde (which pulls in the same `syn`), adding thiserror changed the clean build by less than the run-to-run noise of 2.4 to 3.8 s.

**snafu's context selectors.** snafu's guide, under "Categorize underlying errors by their context", argues it should be easy to bin one underlying error type (such as `io::Error`) into several domain errors with context, and under "Many error types" that each module should have one or more error types scoped to it. Its derive generates a *context selector* per variant, so the call site reads `fs::read_to_string(path).context(ReadExportSnafu { path })?`: the `map_err` discipline above, made the only way to convert. What it buys is enforcement: there is no blanket conversion to reach for by accident. What it costs is a second vocabulary, one generated selector type per variant, on top of the standard traits every Rust programmer already reads.

**One big enum or one per operation.** sqlx returns one 21-variant enum from every operation in the crate; Jewson wants each signature to say which failures are possible. A big enum is easy to use (one type, one `?`) and hard to read (every match lists failures this function cannot produce).

**Opaque or transparent.** Kladov's essay frames it as "how the error will be used": inspected by code, it needs exposed structure; propagated and displayed, it can be encapsulated. Opaque types age well and frustrate callers who need one more predicate; transparent enums are pleasant until the first major release forced by a field change.

This course's position:

1. **Design from the caller's moves.** Variants (or `kind()` values) are the distinct things a caller does; reasons for the same move go one level down or into the message.
2. **Derive with thiserror** unless the crate has no proc-macro dependencies at all and few error types; then hand-write them, and know it is a reversible choice.
3. **Error types per operation family**, merged when their callers handle them identically. Start per module; a crate-wide enum is right when the crate does one thing (a parser).
4. **`#[non_exhaustive]` on every public error enum from day one**, and on struct variants that might grow.
5. **No dependency's type in a public variant** of a crate other people depend on: box it, or put it behind an opaque struct. Inside one workspace this rule relaxes (below).
6. **`#[from]` only where the source is the whole story**; `map_err` wherever the call site knows a path, a line or a field.

## When to break the rule

- **Crates inside one workspace that are published nowhere.** This app's `AppError` has `Database(#[from] sea_orm::DbErr)`. Every crate that sees it is upgraded in the same commit, so there is no semver to protect, and the convenience is worth it.
- **An adapter crate whose whole job is one dependency** (a serde_json extension, say) may expose that dependency's error type: its callers already depend on it, and hiding it would only make them downcast.
- **`#[error(transparent)]` for a variant that adds nothing.** When one module forwards a submodule's error unchanged, transparency avoids a chain link that says "error" twice. It is not a way to dodge writing context.
- **A large source on a hot path.** clippy's `result_large_err` (perf, warn by default) fires above 128 bytes of error. The importer's `ImportError` measured 56 bytes; box a variant's payload when the lint fires, since every `Result` on the success path pays for the size of its error too.

## How it fails in production

**Symptom: every log line from the data layer prints the I/O cause twice; an alert rule that counts distinct messages sees twice as many.** Diagnosis: a layer whose `Display` interpolates its source *and* returns it from `source()`. sqlx 0.9.1 does this: `Io(#[from] io::Error)` has the message `"error communicating with database: {0}"`, so any reporter that walks the chain repeats the `io::Error`. Fix: for your own types, drop the `{0}` and let the reporter walk the chain. For a dependency's, the reporter can skip a source whose text the parent already contains.

**Symptom: the log says `error sending request for url (https://…)` and nothing else; the on-call engineer cannot tell DNS from TLS from a timeout.** Diagnosis: the opposite convention, followed correctly. reqwest's `Display` describes only its own layer and puts the cause in `source()`, and the service logged with `{}`, which prints one layer. Fix: log the chain (`{:#}` on an `anyhow::Error`, or a `report` like the one above), once, at the top; the lesson on [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary) covers where.

**Symptom: after a routine minor upgrade of a library, jobs that used to retry start paging on-call.** Diagnosis: the library added a variant to its `#[non_exhaustive]` error (legal in a minor release) for a failure it used to report as `Unavailable`, and your wildcard arm sends unknown variants to "page". Fix: decide deliberately what the wildcard means: the safe default for a retry policy is usually "retry with a cap", not "page" or "drop". Read error-type changes in your dependencies' changelogs, and give the wildcard arm a log line naming the variant (`{e:?}`) so the first occurrence is visible.

## What a reviewer flags

- **Variants named after crates** (`Io`, `Json`, `Reqwest`, `Sqlx`). Ask what the caller does for each; regroup by that.
- **`#[from]` on a type that arrives from several call sites with different meanings.** Two `io::Error`s with different moves need two variants and `map_err`.
- **`#[error("…: {0}")]` on a variant that also has a source.** Render or return the cause, not both.
- **Messages with capitals or full stops**, or that restate the variant's name ("ParseError: parse error").
- **A dependency's error type in a public variant or a `From` impl** in a published crate. Box it or hide it.
- **A public error enum without `#[non_exhaustive]`.** It cannot be added later without a major release.
- **`Other(String)`** as a catch-all. It is `Result<T, String>` with a variant name; if callers never branch on it, it is a variant that should carry a source.
- **`Rc`, `RefCell` or borrowed fields in an error type.** Errors must be `Send + Sync + 'static`.

## Exercises

```exercise
id: shape-errors-by-what-callers-do
title: "Fix it: a rates error the job runner can act on"
prompt: |
  `convert` turns a user's amount from one currency into another using the day's rates snapshot.
  Its error type was translated from Python exceptions: one variant per source error type. The job
  runner that calls it (the `advice` function in the tests) was written against the error type the
  team agreed in review, and it does not compile yet. Replace `Error` with:

  - `RatesError::Unavailable(io::Error)`: the snapshot could not be read (retry later);
  - `RatesError::CorruptSnapshot { line, source }`: line `line` (counting from 1) of the snapshot is
    not `<CODE> <number>`; `source` is an `Option<ParseIntError>`, `Some` when the number failed to
    parse (alert the publisher);
  - `RatesError::InvalidAmount { amount, source }`: the user's amount is not a whole number of
    cents; `amount` is what they typed and `source` the `ParseIntError` (fix the request);
  - `RatesError::UnsupportedCurrency(String)` (fix the request).

  Both `ParseIntError`s are the same type with different meanings, so think about which conversions
  a `#[from]` can make. Messages follow the standard library's convention: lowercase, no trailing
  punctuation, and no message repeats the text of its own source. The type must be usable as
  `Error + Send + Sync + 'static`.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;
    use std::io;
    use std::num::{NonZeroU64, ParseIntError};

    /// Rates are units of a currency per US dollar, in millionths.
    const ONE_MILLION: NonZeroU64 = NonZeroU64::new(1_000_000).unwrap();

    /// Where the daily rates snapshot lives (an object store, in production).
    pub trait Store {
        fn latest_snapshot(&self) -> io::Result<String>;
    }

    #[derive(Debug, thiserror::Error)]
    pub enum Error {
        #[error("io error: {0}")]
        Io(#[from] io::Error),
        #[error("parse error: {0}")]
        Parse(#[from] ParseIntError),
        #[error("{0}")]
        Other(String),
    }

    /// Converts `amount`, a whole number of cents as the user typed it, from one
    /// currency to another. Each snapshot line is `<CODE> <CODE per USD, in millionths>`.
    pub fn convert(store: &impl Store, amount: &str, from: &str, to: &str) -> Result<u128, Error> {
        let cents: u64 = amount.trim().parse()?;
        let rates = parse_snapshot(&store.latest_snapshot()?)?;
        let rate = |code: &str| {
            rates
                .get(code)
                .copied()
                .ok_or_else(|| Error::Other(format!("Unsupported currency: {code}.")))
        };
        let (from_rate, to_rate) = (rate(from)?, rate(to)?);
        Ok(u128::from(cents) * u128::from(to_rate.get()) / u128::from(from_rate.get()))
    }

    fn parse_snapshot(text: &str) -> Result<HashMap<String, NonZeroU64>, Error> {
        let mut rates = HashMap::from([("USD".to_string(), ONE_MILLION)]);
        for line in text.lines() {
            let (code, micros) = line
                .split_once(' ')
                .ok_or_else(|| Error::Other(format!("Bad snapshot line: {line}")))?;
            rates.insert(code.to_string(), micros.parse()?);
        }
        Ok(rates)
    }
test_file:
  rust: |
    use exercise::*;
    use std::error::Error;
    use std::io;
    use std::num::IntErrorKind;

    /// A store that returns a fixed snapshot, or fails with a fixed error kind.
    struct Fixed(Result<&'static str, io::ErrorKind>);

    impl Store for Fixed {
        fn latest_snapshot(&self) -> io::Result<String> {
            self.0.map(String::from).map_err(io::Error::from)
        }
    }

    const SNAPSHOT: &str = "EUR 920000\nGBP 790000";

    /// The job runner's policy, written against the error type.
    #[derive(Debug, PartialEq)]
    enum Advice {
        RetryLater,
        FixRequest,
        Alert,
    }

    fn advice(err: &RatesError) -> Advice {
        match err {
            RatesError::Unavailable(_) => Advice::RetryLater,
            RatesError::InvalidAmount { .. } | RatesError::UnsupportedCurrency(_) => Advice::FixRequest,
            _ => Advice::Alert,
        }
    }

    #[test]
    fn converts_through_the_snapshot_rates() {
        let got = convert(&Fixed(Ok(SNAPSHOT)), "10000", "EUR", "GBP").unwrap();
        assert_eq!(got, 8586, "100.00 EUR should be 85.86 GBP at these rates");
    }

    #[test]
    fn a_store_outage_is_retryable_and_keeps_the_io_error() {
        let err = convert(&Fixed(Err(io::ErrorKind::TimedOut)), "100", "EUR", "GBP").unwrap_err();
        assert_eq!(advice(&err), Advice::RetryLater, "got {err:?}");
        let io = err.source().and_then(|s| s.downcast_ref::<io::Error>());
        assert_eq!(
            io.map(io::Error::kind),
            Some(io::ErrorKind::TimedOut),
            "the io::Error should be the source, got {err:?}"
        );
    }

    #[test]
    fn a_malformed_amount_is_the_callers_to_fix() {
        let err = convert(&Fixed(Ok(SNAPSHOT)), "12,50", "EUR", "GBP").unwrap_err();
        assert_eq!(advice(&err), Advice::FixRequest, "got {err:?}");
        assert!(
            matches!(&err, RatesError::InvalidAmount { amount, source }
                if amount == "12,50" && *source.kind() == IntErrorKind::InvalidDigit),
            "expected InvalidAmount for \"12,50\" keeping the parse error, got {err:?}"
        );
    }

    #[test]
    fn an_unknown_currency_is_the_callers_to_fix() {
        let err = convert(&Fixed(Ok(SNAPSHOT)), "100", "EUR", "XYZ").unwrap_err();
        assert_eq!(advice(&err), Advice::FixRequest, "got {err:?}");
        assert!(
            matches!(&err, RatesError::UnsupportedCurrency(code) if code == "XYZ"),
            "expected UnsupportedCurrency(\"XYZ\"), got {err:?}"
        );
    }

    #[test]
    fn a_bad_rate_is_corrupt_names_its_line_and_raises_an_alert() {
        let err = convert(&Fixed(Ok("EUR 920000\nGBP 7x0000")), "100", "EUR", "GBP").unwrap_err();
        assert_eq!(advice(&err), Advice::Alert, "got {err:?}");
        assert!(
            matches!(&err, RatesError::CorruptSnapshot { line: 2, .. }),
            "expected CorruptSnapshot at line 2, got {err:?}"
        );
        assert!(
            err.source()
                .is_some_and(|s| s.is::<std::num::ParseIntError>()),
            "the ParseIntError should be the source, got {err:?}"
        );
    }

    #[test]
    fn a_line_without_a_rate_is_corrupt_too() {
        let err = convert(&Fixed(Ok("EUR 920000\nGBP 790000\nJPY")), "1", "EUR", "GBP").unwrap_err();
        assert!(
            matches!(&err, RatesError::CorruptSnapshot { line: 3, .. }),
            "expected CorruptSnapshot at line 3, got {err:?}"
        );
    }

    #[test]
    fn messages_are_lowercase_unpunctuated_and_do_not_repeat_their_source() {
        let errors = [
            convert(&Fixed(Err(io::ErrorKind::TimedOut)), "1", "EUR", "GBP"),
            convert(&Fixed(Ok("GBP 7x0000")), "1", "EUR", "GBP"),
            convert(&Fixed(Ok(SNAPSHOT)), "1.5", "EUR", "GBP"),
            convert(&Fixed(Ok(SNAPSHOT)), "1", "EUR", "XYZ"),
        ];
        for result in errors {
            let err = result.unwrap_err();
            let mut current: Option<&(dyn Error + 'static)> = Some(&err);
            while let Some(e) = current {
                let msg = e.to_string();
                assert!(
                    !msg.starts_with(char::is_uppercase) && !msg.ends_with(['.', '!']),
                    "{msg:?} should be lowercase with no trailing punctuation"
                );
                if let Some(source) = e.source() {
                    assert!(
                        !msg.contains(&source.to_string()),
                        "{msg:?} repeats its source's message {:?}: let the reporter print the source",
                        source.to_string()
                    );
                }
                current = e.source();
            }
        }
    }

    #[test]
    fn the_error_can_cross_threads_and_be_boxed_or_wrapped_by_anyhow() {
        fn assert_bounds<E: Error + Send + Sync + 'static>(_: &E) {}
        let err = convert(&Fixed(Ok(SNAPSHOT)), "x", "EUR", "GBP").unwrap_err();
        assert_bounds(&err);
        let wrapped = anyhow::Error::new(err);
        assert!(wrapped.downcast_ref::<RatesError>().is_some());
    }
hints:
  - "Write the table first: for each failure, which variant does the caller need? Two different `ParseIntError`s land in two different variants, so neither can come from a `From` impl."
  - "`map_err(|source| RatesError::InvalidAmount { amount: amount.to_string(), source })` builds the variant where the amount is in scope. Use `enumerate()` on the snapshot's lines to know the line number."
  - "A field named `source` is the source without any attribute; `#[source]` marks one with another name. `Option<ParseIntError>` works as a source: `None` means no underlying cause."
  - "If a test says a message repeats its source, take the `{0}` or `{source}` out of the `#[error(...)]`: the reporter prints the source after it."
time_limit_ms: 3000
```

```exercise
id: derive-and-hide-the-parser
title: "Make it idiomatic: derive the catalogue error and keep serde_json out of its API"
prompt: |
  `CatalogueError` works and every test passes, but a reviewer on this published crate asks for two
  changes. First, derive `Display` and `Error` with `thiserror` instead of writing them by hand.
  Second, `serde_json::Error` sits in a public variant and in a public `From` impl, which makes
  serde_json part of this crate's API (Rust API Guidelines, C-STABLE): keep the parser's error as the
  source of `Parse`, but boxed as `Box<dyn Error + Send + Sync>`, so no serde_json type, and no
  `anyhow` type, appears in this file. Keep the messages and the `line` field as they are.

  Done when the tests still pass, clippy is quiet, the file has no hand-written `impl Display for`
  or `impl Error for`, and it does not name `serde_json::Error` (or `use serde_json`) or `anyhow`.
languages: [rust]
starter:
  rust: |
    use std::collections::HashSet;
    use std::error::Error;
    use std::fmt;

    /// Why a catalogue could not be loaded.
    #[derive(Debug)]
    pub enum CatalogueError {
        /// The text is not a JSON list of strings.
        Parse {
            line: usize,
            source: serde_json::Error,
        },
        /// The same sku is listed twice.
        Duplicate(String),
        /// The list is empty, which is always a mistake upstream.
        Empty,
    }

    impl fmt::Display for CatalogueError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                CatalogueError::Parse { line, .. } => {
                    write!(f, "catalogue is not a JSON list of skus (line {line})")
                }
                CatalogueError::Duplicate(sku) => write!(f, "sku `{sku}` is listed twice"),
                CatalogueError::Empty => write!(f, "catalogue lists no skus"),
            }
        }
    }

    impl Error for CatalogueError {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            match self {
                CatalogueError::Parse { source, .. } => Some(source),
                _ => None,
            }
        }
    }

    impl From<serde_json::Error> for CatalogueError {
        fn from(source: serde_json::Error) -> Self {
            CatalogueError::Parse {
                line: source.line(),
                source,
            }
        }
    }

    /// Parses a catalogue: a JSON list of distinct skus.
    ///
    /// # Errors
    ///
    /// See [`CatalogueError`].
    pub fn parse_catalogue(text: &str) -> Result<HashSet<String>, CatalogueError> {
        let skus: Vec<String> = serde_json::from_str(text)?;
        if skus.is_empty() {
            return Err(CatalogueError::Empty);
        }
        let mut set = HashSet::new();
        for sku in skus {
            if set.contains(&sku) {
                return Err(CatalogueError::Duplicate(sku));
            }
            set.insert(sku);
        }
        Ok(set)
    }
test_file:
  rust: |
    use exercise::*;
    use std::error::Error;

    #[test]
    fn parses_a_list_of_distinct_skus() {
        let skus = parse_catalogue(r#"["A-1", "B-7"]"#).unwrap();
        assert_eq!(skus.len(), 2, "got {skus:?}");
        assert!(skus.contains("B-7"), "got {skus:?}");
    }

    #[test]
    fn malformed_json_reports_its_line_and_keeps_the_parser_error_as_source() {
        let err = parse_catalogue("[\n  \"A-1\",\n  B-7\n]").unwrap_err();
        assert!(
            matches!(err, CatalogueError::Parse { line: 3, .. }),
            "expected Parse at line 3, got {err:?}"
        );
        assert_eq!(
            err.to_string(),
            "catalogue is not a JSON list of skus (line 3)"
        );
        let source = err.source().map(ToString::to_string).unwrap_or_default();
        assert!(
            source.contains("line 3"),
            "the parser's own error should be the source, got {source:?}"
        );
    }

    #[test]
    fn a_duplicate_sku_is_named() {
        let err = parse_catalogue(r#"["A-1", "B-7", "A-1"]"#).unwrap_err();
        assert!(
            matches!(&err, CatalogueError::Duplicate(sku) if sku == "A-1"),
            "expected Duplicate(\"A-1\"), got {err:?}"
        );
        assert_eq!(err.to_string(), "sku `A-1` is listed twice");
    }

    #[test]
    fn an_empty_list_is_an_error() {
        let err = parse_catalogue("[]").unwrap_err();
        assert!(matches!(err, CatalogueError::Empty), "got {err:?}");
        assert_eq!(err.to_string(), "catalogue lists no skus");
        assert!(err.source().is_none(), "Empty has no underlying cause");
    }

    #[test]
    fn the_error_is_send_sync_and_static() {
        fn assert_bounds<E: Error + Send + Sync + 'static>(_: &E) {}
        assert_bounds(&parse_catalogue("[]").unwrap_err());
    }
forbid:
  - pattern: 'impl\s+(?:[\w:]+::)?Display\s+for\b'
    message: "Derive `Display` with `#[error(\"...\")]` on each variant instead of implementing it by hand."
  - pattern: 'impl\s+(?:[\w:]+::)?Error\s+for\b'
    message: "Derive `Error` with `#[derive(thiserror::Error)]`; a field named `source` becomes `source()`."
  - pattern: 'serde_json\s*::\s*(?:error\s*::\s*)?Error\b|\buse\s+serde_json\b'
    message: "Naming serde_json's error type puts serde_json in this crate's API. Box the parser's error as the source instead."
  - pattern: '\banyhow\b'
    message: "An `anyhow::Error` in a library's public type makes anyhow part of the API too. Use `Box<dyn Error + Send + Sync>`."
hints:
  - "`#[derive(Debug, thiserror::Error)]` plus one `#[error(\"...\")]` per variant replaces both impls. `{line}` and `{0}` name fields."
  - "Without the `From` impl, `?` cannot convert the parser's error. Build the variant at the call site: `.map_err(|e| CatalogueError::Parse { line: e.line(), source: e.into() })?`."
  - "`e.into()` works because the standard library implements `From<E> for Box<dyn Error + Send + Sync>` for every `E: Error + Send + Sync`."
time_limit_ms: 3000
```

## Senior signals

- You design an error type from a table of failures and the caller's move for each, and you can say why two `io::Error`s belong in different variants.
- You can say what `#[derive(thiserror::Error)]` writes (`Display`, `source()`, `From`) and why switching to or from it is not a breaking change.
- You write messages that describe one layer, lowercase and unpunctuated, and leave the chain to the reporter.
- You know what `#[non_exhaustive]` costs callers and buys you, and that it must be there from the first release.
- You keep dependencies' error types out of a published crate's API, with a boxed source, an opaque struct or a kind enum, and you can cite C-STABLE for why.
- You can name the shapes real crates chose (`io::Error` with `ErrorKind`, reqwest's predicates, serde_json's `classify`, sqlx's enum) and the cost of each.
- You take a position on thiserror vs hand-written impls, snafu, one enum vs many, and opaque vs transparent, and you can defend it with a reason that is not taste.

## Check yourself

```quiz
- q: |-
    A function returning `Result<String, LoadError>` runs `fs::read_to_string("settings.toml")?` and the file does not exist. What does `print_chain` print for the error?

    ```rust
    #[derive(Debug, thiserror::Error)]
    pub enum LoadError {
        #[error("read failed: {0}")]
        Read(#[from] std::io::Error),
    }

    pub fn print_chain(e: &dyn std::error::Error) {
        print!("{e}");
        let mut s = e.source();
        while let Some(c) = s { print!(": {c}"); s = c.source(); }
    }
    ```
  options: ["`read failed: No such file or directory (os error 2): No such file or directory (os error 2)`", "`read failed: No such file or directory (os error 2)` once", "It does not compile: a `#[from]` field cannot also appear in the message", "`read failed` only, because `#[from]` does not set a source"]
  answer: 0
  explanation: >-
    #[from] makes the field the source, so source() returns the io::Error, and the #[error] message also interpolates it with {0}. The chain walker prints the cause twice. The standard library's Error docs say a wrapped error should be returned from source() or rendered in Display, not both; drop the {0}. Interpolating a #[from] field is legal, which is why this ships.
- q: |-
    Which of these attributes fails to compile?

    ```rust fails
    use std::{error::Error, io, num::ParseIntError, path::PathBuf};

    #[derive(Debug, thiserror::Error)]
    pub enum ConfigError {
        #[error("could not read {}", .path.display())]
        Read { path: PathBuf, #[from] source: io::Error },   // A
        #[error("invalid value for `{key}`")]
        Invalid { key: String, source: ParseIntError },     // B
        #[error(transparent)]
        Other(#[from] Box<dyn Error + Send + Sync>),        // C
    }
    ```
  options: ["A: `#[from]` allows no fields besides the source", "None: all three compile and generate a `From` impl each", "C: `transparent` needs a named field, not a tuple field", "B: a field named `source` needs an explicit `#[source]`"]
  answer: 0
  explanation: >-
    thiserror rejects A with "deriving From requires no fields other than source and backtrace": a From impl receives only the io::Error, so it cannot fill in the path. Build that variant with map_err at the call site. A field named source is a source without any attribute, and transparent works on a single tuple field. B generates no From impl because it has no #[from].
- q: >-
    Your crate is at 1.4.0. Its public `pub enum FetchError` has no `#[non_exhaustive]`. A pull request adds a variant `RateLimited { retry_after: Duration }` and asks to release 1.5.0. What does a reviewer say?
  options: ["Fine, if `#[non_exhaustive]` is added to the enum in the same release", "It must be 2.0.0: callers' exhaustive matches stop compiling", "It must be 2.0.0, but only because the new variant has a field", "Fine: adding a variant is a minor change under Cargo's semver rules"]
  answer: 1
  explanation: >-
    The Cargo Book lists adding enum variants without non_exhaustive as a major change, because a downstream match with no wildcard no longer covers every case. Adding #[non_exhaustive] to a shipped enum is itself major, so doing both at once is still 2.0.0. The new variant's field is irrelevant; a unit variant breaks the same matches.
- q: |-
    A published crate (1.x) has this public error type. Which line would a reviewer ask to change?

    ```rust
    #[derive(Debug, thiserror::Error)]
    #[non_exhaustive]
    pub enum SyncError {
        #[error("remote rejected the batch")]
        Rejected { status: u16 },                        // 1
        #[error("could not decode the remote's reply")]
        Decode(#[from] serde_json::Error),               // 2
        #[error("batch {id} is too large")]
        TooLarge { id: u64, size: usize },               // 3
    }
    ```
  options: ["Line 2: it makes serde_json part of this crate's public API", "Line 1: a status code belongs in the message, not a field", "Line 3: the message should end with a full stop", "None: with `#[non_exhaustive]`, every variant can change freely"]
  answer: 0
  explanation: >-
    A public variant holding serde_json::Error, plus the From impl #[from] generates, puts serde_json in the public API (API Guidelines, C-STABLE): a major serde_json release forces a major release here. Box the source as Box<dyn Error + Send + Sync> or hide it behind an opaque type with predicates. non_exhaustive lets you add variants, not change existing ones; messages are lowercase without trailing punctuation.
- q: >-
    You maintain a JSON-like parser library. Callers either print the error or, in streaming code, check whether the input simply ended too early so they can wait for more bytes. Which public error design fits best?
  options: ["`String` messages, since callers mostly print them anyway", "A public enum with one variant per grammar rule that can fail", "An opaque struct with `line()`, `column()` and an `is_eof()` predicate", "`Box<dyn Error + Send + Sync>`, so the parser can change freely"]
  answer: 2
  explanation: >-
    Callers make exactly one decision (wait for more input or give up), and every failure shares a position, which is the case for a struct with private internals and accessors; serde_json's Error with line(), column() and classify() is that design. An enum per grammar rule exposes internals nobody branches on and makes every grammar change a breaking one. A bare box or a String removes the one question callers need answered.
- q: |-
    What happens when you build this?

    ```rust fails
    use std::error::Error;

    #[derive(Debug, thiserror::Error)]
    #[error("the pricing service failed")]
    pub struct PricingError {
        source: Box<dyn Error>,
    }

    pub fn price(sku: &str) -> Result<u64, PricingError> {
        sku.parse().map_err(|e| PricingError { source: Box::new(e) })
    }

    pub fn total(skus: &[&str]) -> anyhow::Result<u64> {
        skus.iter().map(|s| Ok(price(s)?)).sum()
    }
    ```
  options: ["It fails: `?` cannot convert, because `PricingError` is not `Send` or `Sync`", "It compiles: `?` converts any type that implements `Error` into `anyhow::Error`", "It fails: thiserror cannot derive `Error` for a struct holding a `Box<dyn Error>`", "It compiles, but `total` panics if the error is sent to another thread"]
  answer: 0
  explanation: >-
    anyhow::Error requires Error + Send + Sync + 'static, and PricingError holds a Box<dyn Error>, which is neither Send nor Sync, so From<PricingError> for anyhow::Error does not exist and rustc reports E0277 twice. The derive itself is fine, which is the trap: the library compiles and its callers' builds fail. The API Guidelines' C-GOOD-ERR asks error types to be Send and Sync; box sources as Box<dyn Error + Send + Sync>.
```
