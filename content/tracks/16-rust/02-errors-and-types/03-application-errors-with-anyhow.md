---
slug: application-errors-with-anyhow
title: "Application errors with anyhow: context, reports and where the boundary sits"
description: Use anyhow the way the ecosystem does, with context that reads as a chain, the {} / {:#} / {:?} reports, bail! and ensure!, downcasting and why needing it is a smell, main's exit status, the measured cost of an anyhow::Error with and without backtraces, and where the typed-error boundary sits in a real service.
minutes: 45
difficulty: hard
tags: [rust, errors, anyhow, context, backtraces, languages]
---
The importer library from [the lesson on thiserror](/learn/rust/errors-and-types/library-errors-with-thiserror) has a caller now: a nightly job runner, a binary that reads a small config file, lists the exports that landed overnight, and imports each one. In Python it would wrap every failure in the program's own exception:

```python
class RunnerError(Exception):
    pass


def load_config(path):
    ...
    try:
        max_files = int(value)
    except ValueError as e:
        raise RunnerError(f"bad config: {e}")
```

Fresh from writing a library error with thiserror, the Rust version gets one too:

```rust
#[derive(Debug, thiserror::Error)]
enum RunnerError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("bad config: {0}")]
    Config(String),
    #[error("import error: {0}")]
    Import(#[from] ImportError),
}
```

```rust
fn load_config(path: &Path) -> Result<Config, RunnerError> {
    let text = fs::read_to_string(path)?;
    let (mut exports, mut catalogue, mut max_files) = (None, None, 100);
    for line in text.lines() {
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| RunnerError::Config(format!("Invalid line: {line}")))?;
        let value = value.trim();
        match key.trim() {
            "exports" => exports = Some(PathBuf::from(value)),
            "catalogue" => catalogue = Some(PathBuf::from(value)),
            "max_files" => {
                max_files = value
                    .parse()
                    .map_err(|e: ParseIntError| RunnerError::Config(e.to_string()))?;
            }
            other => return Err(RunnerError::Config(format!("Unknown key {other}"))),
        }
    }
    Ok(Config {
        exports: exports.ok_or_else(|| RunnerError::Config("missing exports".into()))?,
        catalogue: catalogue.ok_or_else(|| RunnerError::Config("missing catalogue".into()))?,
        max_files,
    })
}
```

`main` returns `Result<(), RunnerError>`. Here is what an operator sees on four bad nights: an export still uploading (a dangling symlink in the exports directory), a config file that does not exist, `max_files = ten`, and an export with `two` as a quantity:

```text
Error: Import(ExportUnavailable { path: "exports/2026-12-02.csv", source: Os { code: 2, kind: NotFound, message: "No such file or directory" } })
Error: Io(Os { code: 2, kind: NotFound, message: "No such file or directory" })
Error: Config("invalid digit found in string")
Error: Import(ExportRejected { path: "exports/2026-12-01.csv", line: 3, source: Quantity(ParseIntError { kind: InvalidDigit }) })
```

Each exited with status 1. The reviewer's comments:

1. **Nobody matches on `RunnerError`.** Its only consumer is `main`, which prints it. Lesson 2's design question, "what can the caller do?", has one answer here: report and exit. Four variants, three `From` impls and a `Display` per variant buy nothing a single opaque type would not.
2. **`main` printed `Debug`, not your messages.** Returning `Err` from `main` prints `Error: ` followed by the `Debug` form. The careful `#[error(...)]` strings never appear, and the operator reads `Os { code: 2, … }` without learning which file was missing.
3. **`RunnerError::Config(e.to_string())` flattened the cause.** The `ParseIntError` is now text: no type, no chain, and no line number or key name to go with "invalid digit found in string". Python's `raise … from e` would at least have kept the cause.
4. **The one decision the program had to make was not made.** An export that has not finished uploading should be retried tomorrow, not abort tonight's whole run. `?` turned `ExportUnavailable` into exit status 1 before anything could look at it.

## The idiom: `anyhow::Result` and context

```rust
fn load_config(path: &Path) -> Result<Config> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let (mut exports, mut catalogue, mut max_files) = (None, None, 100);
    for (i, line) in text.lines().enumerate() {
        let (key, value) = line
            .split_once('=')
            .with_context(|| format!("line {}: expected `key = value`", i + 1))?;
        let value = value.trim();
        match key.trim() {
            "exports" => exports = Some(PathBuf::from(value)),
            "catalogue" => catalogue = Some(PathBuf::from(value)),
            "max_files" => {
                max_files = value
                    .parse()
                    .with_context(|| format!("line {}: `max_files` must be a number", i + 1))?;
            }
            other => bail!("line {}: unknown key `{other}`", i + 1),
        }
    }
    ensure!(max_files > 0, "`max_files` must be at least 1");
    Ok(Config {
        exports: exports.context("`exports` is not set")?,
        catalogue: catalogue.context("`catalogue` is not set")?,
        max_files,
    })
}
```

```rust
    let (mut imported, mut retry) = (0, Vec::new());
    for path in entries {
        match import(&path, &config.catalogue) {
            Ok(n) => imported += n,
            // The one failure this program handles: decided while the type is known.
            Err(ImportError::ExportUnavailable { .. }) => retry.push(path),
            // The library's message already names the file: no context to add.
            Err(e) => return Err(e.into()),
        }
    }
    Ok((imported, retry))
}

fn main() -> Result<()> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "runner.conf".into());
    let config = load_config(Path::new(&path)).context("loading configuration")?;
    let (imported, retry) = run(&config).context("running the nightly import")?;
    println!(
        "imported {imported} orders; {} exports to retry",
        retry.len()
    );
    Ok(())
}
```

The same four nights:

```text
imported 2 orders; 1 exports to retry

Error: loading configuration

Caused by:
    0: reading nope.conf
    1: No such file or directory (os error 2)

Error: loading configuration

Caused by:
    0: line 3: `max_files` must be a number
    1: invalid digit found in string

Error: running the nightly import

Caused by:
    0: export exports/2026-12-01.csv rejected at line 3
    1: invalid quantity
    2: invalid digit found in string
```

The first run exited 0 with one export queued for retry; the other three exited 1. What changed, piece by piece:

- **`anyhow::Result<T>`** is `Result<T, anyhow::Error>`. `?` converts any error that is `std::error::Error + Send + Sync + 'static` into an `anyhow::Error`, through a blanket `From` impl, so there is no enum to maintain and no `From` to write.
- **`.context(…)` and `.with_context(|| …)`** come from anyhow's `Context` trait, implemented for `Result` and for `Option`. On an `Err` they wrap the error in a new layer whose message is your context and whose `source()` is the original error. This is Python's `raise RunnerError(…) from e`, in one call. On an `Option`, `None` becomes an error with your message (`exports.context("…")`).
- **`bail!` and `ensure!`** return early with a new error: `bail!(…)` is `return Err(anyhow!(…))`, and `ensure!(cond, …)` bails when `cond` is false.
- **The decision is made before the type is erased.** `run` matches the typed `ImportError` from the library, handles the one variant it has a policy for, and converts the rest with `e.into()`. Everything above `run` only adds context and reports.

## What an `anyhow::Error` is

anyhow's documentation describes `Error` as working "a lot like `Box<dyn std::error::Error>`", with three differences: it requires `Send`, `Sync` and `'static`; it guarantees a backtrace is available; and it "is represented as a narrow pointer — exactly one word in size instead of two". A `Box<dyn Error>` is a fat pointer, data plus vtable. anyhow puts the vtable pointer inside the heap allocation, next to the error and the backtrace, so the handle is one pointer and `Result<(), anyhow::Error>` is as small as the error. Measured with `size_of` (anyhow 1.0.105, Rust 1.98.1, x86-64):

| Type | Bytes |
|---|---|
| `anyhow::Error`, `Result<(), anyhow::Error>` | 8 |
| `Result<u64, anyhow::Error>` | 16 |
| `Box<dyn Error + Send + Sync>` | 16 |
| `std::io::Error` | 8 |

Building one costs one allocation, and capturing a backtrace if backtraces are enabled. anyhow calls `std::backtrace::Backtrace::capture()`, which checks the environment variables documented in `std::backtrace`: `RUST_LIB_BACKTRACE=1` turns error backtraces on, `RUST_BACKTRACE=1` turns on both panic and error backtraces, and `RUST_LIB_BACKTRACE=0` turns error backtraces off even when `RUST_BACKTRACE` is set. Measured in a release build on a 32-thread Ryzen 9 9950X3D under WSL2, best of three rounds (200,000 iterations without backtraces, 5,000 with), two runs each; where they differed, the table shows both:

| Operation (failure path unless noted) | No backtrace | `RUST_LIB_BACKTRACE=1` |
|---|---|---|
| Return the `io::Error` itself | 0.5 ns | 0.5 ns |
| `Box<dyn Error + Send + Sync>::from(io_err)` | 6.5 ns | 6.4 ns |
| `anyhow::Error::from(io_err)` (what `?` does) | 14.7 ns | 1,084 ns |
| `.context("reading config")` | 15.1 ns | 1,078–1,112 ns |
| `.with_context(\|\| format!(…))` | 33–35 ns | 1,130–1,160 ns |
| Success path: `.context(format!(…))` | 22 ns | 21 ns |
| Success path: `.with_context(\|\| format!(…))` | 0.9 ns | 0.9 ns |
| First `{:?}` of the error (symbolises the backtrace, if any) | 2.4–4 µs | 320–337 ms |

Three things in that table matter in practice. Without backtraces an `anyhow::Error` costs about what one small allocation costs, so error paths can use it freely. With them, every error costs a stack walk, about 1 µs, and the first time one is printed the process resolves symbols from debug info, which took a third of a second here. And the success path pays only for what you make it pay: `.context(format!(…))` formats a string on every call, failure or not, which is why `with_context` exists.

The four ways to print an error, on a two-layer chain (the program below):

```rust
use anyhow::{Context, Result};

fn import_line(number: usize, line: &str) -> Result<u32> {
    let (_sku, quantity) = line.split_once(',').context("expected `sku,quantity`")?;
    quantity
        .trim()
        .parse::<u32>()
        .with_context(|| format!("reading the quantity on line {number}"))
}

fn import(name: &str, text: &str) -> Result<u32> {
    let mut total = 0;
    for (i, line) in text.lines().enumerate().skip(1) {
        total += import_line(i + 1, line).with_context(|| format!("importing {name}"))?;
    }
    Ok(total)
}

fn main() {
    let err = import("2026-12-01.csv", "sku,quantity\nA-1, 2\nB-7, two").unwrap_err();
    println!("{{}}   {err}");
    println!("{{:#}} {err:#}");
    println!("{{:?}}\n{err:?}");
    println!("{{:#?}}\n{err:#?}");
}
```

```text
{}   importing 2026-12-01.csv
{:#} importing 2026-12-01.csv: reading the quantity on line 3: invalid digit found in string
{:?}
importing 2026-12-01.csv

Caused by:
    0: reading the quantity on line 3
    1: invalid digit found in string
{:#?}
Error {
    context: "importing 2026-12-01.csv",
    source: Error {
        context: "reading the quantity on line 3",
        source: ParseIntError {
            kind: InvalidDigit,
        },
    },
}
```

| Format | Prints | Use it for |
|---|---|---|
| `{}` | The outermost message only | A short message for a user, when the detail is logged elsewhere |
| `{:#}` | The whole chain on one line, joined with `": "` | Log lines and anything that must stay on one line |
| `{:?}` | The chain as a list, plus the backtrace if one was captured | What `main` prints; a terminal |
| `{:#?}` | The struct-style `Debug` of every layer | Debugging the error value itself |

With `RUST_LIB_BACKTRACE=1`, the same `{:?}` gains a `Stack backtrace:` section; its first frames (paths shortened) show where it was captured:

```text
Stack backtrace:
   0: <core::num::error::ParseIntError as anyhow::context::ext::StdError>::ext_context::<alloc::string::String>
             at …/anyhow-1.0.105/src/backtrace.rs:10:14
   1: <core::result::Result<u32, core::num::error::ParseIntError> as anyhow::Context<u32, core::num::error::ParseIntError>>::with_context::<alloc::string::String, blk::import_line::{closure#0}>
             at …/anyhow-1.0.105/src/context.rs:65:37
   2: blk::import_line
             at ./src/main.rs:8:10
   3: blk::import
             at ./src/main.rs:14:18
   4: blk::main
             at ./src/main.rs:20:15
```

The backtrace is captured once, where the error first became an `anyhow::Error` (frame 2, the `with_context` in `import_line`); later context layers reuse it. If the library error had been created deep inside a dependency and only converted at your `?`, the trace starts at your `?`, not at the root cause.

## Writing context that reads as a chain

Context is read as a sentence: each layer, outermost first, joined by colons. So write each layer as **what was being attempted**, in the lowercase, unpunctuated style of every other error message, and let the innermost error say what went wrong:

| Chain | Problem |
|---|---|
| `Failed!: error: io error: No such file or directory (os error 2)` | Every layer says "it failed"; nothing says what was being done |
| `failed to load config: failed to read file: No such file or directory (os error 2)` | Better, but "failed to" is noise in every link, and the file is still unnamed |
| `loading configuration: reading /etc/runner.conf: No such file or directory (os error 2)` | Reads as a stack of activities; the file is named where it was known |

Three rules produce the third line:

1. **Add context where you know something the error does not.** An `io::Error` never contains a path, so the call that has the path adds it. `main` knows that it was loading configuration; `load_config` knows which file.
2. **Do not repeat what the error already says.** `run` adds no context to an `ImportError`, because the library's message already names the file and line; `importing exports/2026-12-01.csv: export exports/2026-12-01.csv rejected at line 3` says the path twice.
3. **Use `with_context` when the message is built**, `context` when it is a literal. The table above measured the difference: 22 ns against under 1 ns on every successful call.

One wrinkle: anyhow's own README writes context messages capitalised ("Failed to read instrs from …"), against the standard library's lowercase convention. Pick lowercase: the chain is joined with colons, and capitals in the middle of a sentence read as noise.

`anyhow!`, `bail!` and `ensure!` create errors rather than wrap them (behaviour checked on anyhow 1.0.105):

| You write | You get |
|---|---|
| `anyhow!("unknown key `{key}`")` | An `anyhow::Error` with that message; it downcasts to `String` (or `&'static str` for a plain literal) |
| `anyhow!(e)` where `e: Error + Send + Sync + 'static` | The error itself, still downcastable to its type |
| `bail!(…)` | `return Err(anyhow!(…))` |
| `ensure!(max_files > 0, "…")` | `if !(max_files > 0) { bail!("…") }` |
| `ensure!(max_files > 0)` with no message | The message ``Condition failed: `max_files > 0` (0 vs 0)``, with both operand values |

## Downcasting, and why needing it is a smell

An `anyhow::Error` can be asked for the type it came from: `err.downcast_ref::<ImportError>()` returns `Some(&ImportError)` if that is what was wrapped. anyhow's `Context` documentation, under "Effect on downcasting", promises that adding context never breaks a downcast that worked before: after attaching context `C` to an error `E`, the result downcasts to `C` or to `E`. What it does not do is search the `source()` chain:

```rust
use anyhow::{Context, Result};
use std::io;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("could not read export {path}")]
    ExportUnavailable { path: String, source: io::Error },
}

fn import(path: &str) -> Result<usize, ImportError> {
    let source = io::Error::from(io::ErrorKind::NotFound);
    let path = path.to_string();
    Err(ImportError::ExportUnavailable { path, source })
}

fn run() -> Result<usize> {
    import("exports/2026-12-02.csv").context("importing the nightly exports")
}

fn main() {
    let err = run().context("running the nightly import").unwrap_err();
    // Two layers of context sit above the ImportError; the downcast sees through them.
    println!("ImportError: {}", err.downcast_ref::<ImportError>().is_some());
    // The io::Error is the ImportError's source, which anyhow did not wrap.
    println!("io::Error:   {}", err.downcast_ref::<io::Error>().is_some());
    let in_chain = err.chain().find_map(|e| e.downcast_ref::<io::Error>());
    println!("in chain:    {:?}", in_chain.map(io::Error::kind));
}
```

```text
ImportError: true
io::Error:   false
in chain:    Some(NotFound)
```

Trace the three lookups:

| Lookup | What anyhow checks | Result |
|---|---|---|
| `downcast_ref::<ImportError>()` | The outer context's type, then the error each context layer wrapped, down to the `ImportError` | Found |
| `downcast_ref::<io::Error>()` | The same layers; the `io::Error` is inside the `ImportError`, a level anyhow did not create | `None` |
| `chain().find_map(…)` | Every error in the `source()` chain, outermost first | Found, three levels down |

Downcasting works, and sometimes it is the right tool: a top-level reporter that maps a few known causes to exit codes, or a test asserting that the cause survived. As a *design*, it is a smell for three reasons. The compiler no longer checks the decision: if the library renames `ExportUnavailable` or wraps it one level deeper, the `downcast_ref` still compiles and silently returns `None`. Nothing tells you which types can be inside: the signature says `anyhow::Error`, so the list of things worth checking lives in someone's head. And if two versions of the library end up in your dependency graph, `downcast_ref::<ImportError>()` names one of them, and errors from the other never match. The runner avoids all three by deciding in `run`, where `import` still returns `Result<usize, ImportError>`. When you find yourself downcasting to make a decision, move the decision down to where the type is still visible, or give that layer a typed error.

## `main`, exit status and what the process prints

`fn main() -> anyhow::Result<()>` works because the standard library implements `Termination` for `Result<T, E>` whenever `E: Debug`. On `Err`, the process writes `Error: ` and the error's `Debug` form to stderr and returns `EXIT_FAILURE`, which is 1 on Linux; the transcripts above are that output. anyhow's `Debug` is the multi-line report, which is why returning `anyhow::Result` from `main` is the ecosystem's default for command-line tools, and why the habit's derived `Debug` was so unreadable.

When the exit status itself carries meaning (a scheduler that retries on 75, `EX_TEMPFAIL` in BSD's `sysexits.h`, and alerts on anything else), return `std::process::ExitCode` from `main`, print the report yourself with `eprintln!("error: {err:?}")`, and choose the code from a decision you made while the error was still typed.

## Where the library/binary boundary sits

The ecosystem's convention has two sides, and anyhow's README states both: use thiserror "if you are a library that wants to design your own dedicated error type(s) so that on failures the caller gets exactly the information that you choose", and anyhow "if you don't care what error type your functions return, you just want it to be easy. This is common in application code." The words "library" and "application" are shorthand. The real test is the one from lesson 2: **does anyone above this function branch on the failure?** If yes, return a type they can match. If every caller only adds context and passes it up, return `anyhow::Error`.

That is why `anyhow::Error` in a published library's public API is the mistake reviewers flag. The caller's only options are to print it or to downcast, and downcasting is the smell above. The caller also inherits anyhow as a dependency of its own API, and `anyhow::Error` does not itself implement `std::error::Error` (it dereferences to `dyn Error` instead), so it does not fit code that is generic over error types:

```rust fails
pub fn log_chain(err: &impl std::error::Error) {
    eprintln!("{err}");
}

pub fn report(err: anyhow::Error) {
    log_chain(&err);
}
```

```text
error[E0277]: the trait bound `anyhow::Error: std::error::Error` is not satisfied
 --> src/lib.rs:6:15
  |
6 |     log_chain(&err);
  |     --------- ^^^^ the trait `std::error::Error` is not implemented for `anyhow::Error`
  |     |
  |     required by a bound introduced by this call
  |
note: required by a bound in `log_chain`
 --> src/lib.rs:1:29
  |
1 | pub fn log_chain(err: &impl std::error::Error) {
  |                             ^^^^^^^^^^^^^^^^^ required by this bound in `log_chain`
```

(`log_chain(&*err)` would not compile either, since `impl Error` needs a sized type; the fix is to take `&dyn Error`, which `&*err` provides.) The nuance runs the other way too: **private layers of a library may use anyhow**. A crate's internal plumbing whose failures all end up in one public `Internal` or `Other` variant can use anyhow inside and convert at the public edge, as long as no public signature mentions it.

In a service, "the application" has library-like layers, and the boundary sits between layers, not between crates:

| Layer | Who branches on its failures | Error type |
|---|---|---|
| Domain and services (`authenticate`, `reserve_stock`) | Handlers: not found, conflict, validation, unauthorised map to different responses | Typed, with thiserror (this app's `AppError` in `crates/core`) |
| Infrastructure the domain only propagates (a startup task, a report export, an internal client whose failures are all "internal") | Nobody: they are logged and turned into one generic failure | `anyhow::Result`, with context |
| `main`, startup, CLI tools, background jobs | The operator, by reading | `anyhow::Result` |

The two meet where a typed error needs to carry an opaque one. This app does it with `impl From<anyhow::Error> for AppError`, which formats the whole chain with `{e:#}` into `AppError::Internal`, so `?` works from anyhow-returning helpers inside typed services and the operator still gets the full chain in the log; [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) follows one failure through it. How a typed error becomes an HTTP status, and where the chain is logged exactly once, is the subject of the lesson on [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary).

## The alternatives, compared

| | anyhow | eyre + color-eyre | snafu (`Whatever`, `Report`) | `Box<dyn Error + Send + Sync>` | miette |
|---|---|---|---|---|---|
| What it is | Opaque error with context | A fork of anyhow with pluggable report handlers | A derive for typed errors, plus an opaque `Whatever` and a `Report` for `main` | The standard library's trait object | Diagnostics for humans: codes, help text, labelled source spans |
| Adding context | `.context()`, `.with_context()` | `.wrap_err()`, `.wrap_err_with()` | Context selectors, or `whatever_context` for `Whatever` | `map_err` by hand | `.into_diagnostic()`, `.wrap_err()` |
| Report | `{:?}` chain plus backtrace | color-eyre: coloured chain, backtrace, `tracing` span trace, custom sections | `Report` prints the chain and backtrace | `Debug` of the outer error only | Graphical report with the source snippet (with its `fancy` feature) |
| Size of the handle | 8 bytes (measured) | Not measured here | Depends on your types | 16 bytes (measured) | Not measured here |
| Fits best | Services, CLIs, jobs | CLIs where the report is the product, with `tracing` | Teams that want context at every conversion, everywhere | `main` and tests with no dependency | Compilers, linters, config validators |

Versions read: eyre 0.6.14, color-eyre 0.6.5, snafu 0.9.2, miette 7.6.0, on docs.rs. Two details from their documentation matter when choosing. eyre renamed `Context` to `WrapErr` and does not implement it for `Option`, because there is no error to wrap (it offers `ok_or_eyre` instead). color-eyre warns that in debug builds it "behaves noticably worse than `eyre`" because of backtrace capture, and recommends building the `backtrace` crate with `opt-level = 3` in the dev profile. miette's documentation says libraries should return concrete error types (deriving its `Diagnostic` alongside thiserror's `Error`) and leave `miette::Result` to applications.

What the majority uses: on crates.io, anyhow had about 354 million downloads in the 90 days to 12 December 2026, against about 30 million for eyre, 32 million for snafu and 33 million for miette. Downloads count every build that pulls a crate in as a dependency, so they overstate direct use, but an order of magnitude is not noise.

## What the community settled on, and where it still argues

Settled: an opaque, context-carrying error for code whose only move is to report, typed errors where someone branches, and `{:#}` or `{:?}` (never `{}`) wherever an error is logged. Both READMEs say it, and this app's own split (`AppError` typed in `crates/core`, `anyhow` at the edges) follows it.

**"anyhow for applications, thiserror for libraries" is a slogan, not the rule.** Luca Palmieri's [Error Handling In Rust - A Deep Dive](https://www.lpalmieri.com/posts/error-handling-rust/) (2021) calls it "a common Rust myth": "You need to reason about intent." If the caller will behave differently per failure mode, use an enum; if the caller will give up and report, use an opaque error, even in a library. This lesson's position is the same test, with one practical addition: a published library rarely knows that none of its callers will branch, so its default stays a typed error.

**anyhow or eyre.** eyre's pluggable handler is the reason to choose it: color-eyre's span traces show which `tracing` spans were active, which a backtrace cannot. The cost is a smaller ecosystem and a slower debug build. For a service that already logs through `tracing`, anyhow plus structured logging covers the same need.

**snafu everywhere.** snafu's guide says it is "designed to be used equally well in libraries and end-user applications", and its users apply context selectors even in binaries, so every conversion is named. That buys precise messages at the cost of a type per failure in code nobody matches on.

**`Box<dyn Error + Send + Sync>`.** It needs no dependency and is enough for a twenty-line tool or a test. It has no context method and its handle is twice the size, and once you write `map_err(|e| format!(…).into())` twice you have reinvented anyhow badly.

This course recommends **anyhow** for binaries, jobs and the propagate-only layers of services; thiserror for every layer someone branches on; color-eyre when a CLI's report is part of its user interface; miette when the errors are about a file the user wrote.

## When to break the rule

- **A library's private plumbing.** anyhow behind a public `Internal(#[source] …)` variant or an opaque error is fine; no public signature mentions it.
- **Tests and examples.** A test returning `anyhow::Result<()>` reads well, but its failure output has no line number; lesson 1's case for `unwrap` in tests still stands when the location matters.
- **One decision at the very top.** A CLI mapping two or three known causes to distinct exit codes can downcast in `main`, with a test per mapping, rather than threading a typed error through every layer.
- **Hot failure paths.** If an error path runs thousands of times a second (a validation failure per request, a cache miss modelled as an error), keep it typed and allocation-free there; at 15 ns it is cheap, but at 1 µs with backtraces it is not.

## How it fails in production

**Symptom: after an incident someone sets `RUST_BACKTRACE=1` in the production environment "to get better panic reports"; a week later p99 latency on the order API has crept up and CPU is higher, with no deploy.** Diagnosis: every `anyhow::Error` now captures a backtrace, including the thousands a minute created for expected failures such as a cache lookup that misses and is converted through anyhow. Each costs about 1 µs instead of 15 ns, and the first one printed spent a third of a second symbolising. Fix: `RUST_LIB_BACKTRACE=0` alongside `RUST_BACKTRACE=1` keeps panic backtraces and turns error backtraces off (both documented in `std::backtrace`); keep expected failures out of anyhow altogether.

**Symptom: a job's failure alert says only `running the nightly import`.** Diagnosis: the log statement used `{}` (or `%err` in a `tracing` macro, which uses `Display`), which prints the outermost layer of an `anyhow::Error`. Fix: log with `{:#}` for one line or `{:?}` for the report, and grep the codebase for error logging that uses plain `Display`.

**Symptom: exports that have not finished uploading stop being retried and start failing the nightly run, after a routine dependency upgrade.** Diagnosis: the retry decision was a downcast at the top, `err.downcast_ref::<order_import::ImportError>()`. The upgrade moved the library's error type (or introduced a second version of the crate into the graph), the downcast compiled, and it returned `None` from then on. Fix: decide where the typed error is still in the signature, as `run` does, and test the decision with the failure it handles.

## What a reviewer flags

- **An error enum in a binary that nothing matches on.** Replace it with `anyhow::Result` and context.
- **`map_err(|e| anyhow!("…: {e}"))` or `RunnerError::X(e.to_string())`.** Both flatten the cause into text; `.context()` keeps it as the source.
- **Context that says what went wrong** ("failed to …", "error: …") instead of what was being attempted, or that repeats the inner message.
- **`.context(format!(…))`.** Builds the string on every success; use `with_context`.
- **Logging an error with `{}`.** Prints one layer; use `{:#}` or `{:?}`.
- **`downcast_ref` used to make a decision** away from the top level. Decide where the type is visible.
- **`anyhow::Result` in a published library's public signature.** Give callers a type they can match.
- **`RUST_BACKTRACE=1` in production without `RUST_LIB_BACKTRACE=0`**, when errors are frequent.

## Exercises

```exercise
id: decide-before-you-erase
title: "Fix it: decide on the type before the error becomes anyhow"
prompt: |
  `refresh` publishes the day's exchange-rate snapshot, or rejects it at the first corrupt line so
  the provider can be told. It decides by reading the text of an `anyhow::Error`: it looks for a
  message starting with `line ` and parses the number back out. Someone reworded one message, and
  now a snapshot with a bad rate is reported as an error to the scheduler instead of being
  rejected. `parse_rates` is also used by another crate's reconciliation job, which needs the line
  number too.

  Give `parse_rates` a typed error, `RatesError`, derived with `thiserror`, with a
  `line(&self) -> usize` method. For a line without a space, its message is "line 2: expected"
  followed by `<CODE> <rate>` in backticks; for a rate that does not parse, "line 2: invalid rate",
  with the `ParseIntError` as the source (the tests show both exactly). Then make `refresh` branch on that type, not on text. `refresh`
  keeps returning `anyhow::Result` with the same context for a fetch failure.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use anyhow::{Context, Result, bail};
    use std::io;

    #[derive(Debug, PartialEq, Eq)]
    pub struct Rate {
        pub code: String,
        pub micros: u64,
    }

    /// Parses a snapshot: one `<CODE> <units per USD, in millionths>` per line.
    /// Used by `refresh`, and by the reconciliation job in another crate.
    pub fn parse_rates(text: &str) -> Result<Vec<Rate>> {
        let mut rates = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let Some((code, micros)) = line.split_once(' ') else {
                bail!("line {}: expected `<CODE> <rate>`", i + 1);
            };
            let micros = micros
                .parse()
                .with_context(|| format!("invalid rate on line {}", i + 1))?;
            rates.push(Rate {
                code: code.to_string(),
                micros,
            });
        }
        Ok(rates)
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum Outcome {
        /// The snapshot was valid and this many rates were published.
        Published(usize),
        /// The snapshot is corrupt at this line: tell the provider, keep yesterday's rates.
        Rejected { line: usize },
    }

    /// Fetches the day's snapshot and publishes it, or rejects it if it is corrupt.
    /// A failure to fetch is an error for the scheduler to report.
    pub fn refresh(fetch: impl FnOnce() -> io::Result<String>) -> Result<Outcome> {
        let text = fetch().context("fetching the rates snapshot")?;
        match parse_rates(&text) {
            Ok(rates) => Ok(Outcome::Published(rates.len())),
            Err(e) if e.to_string().starts_with("line ") => {
                let message = e.to_string();
                let number = message["line ".len()..]
                    .split(':')
                    .next()
                    .unwrap_or_default();
                Ok(Outcome::Rejected {
                    line: number.parse()?,
                })
            }
            Err(e) => Err(e.context("publishing the rates snapshot")),
        }
    }
test_file:
  rust: |
    use exercise::*;
    use std::error::Error;
    use std::io;
    use std::num::ParseIntError;

    fn snapshot(text: &'static str) -> impl FnOnce() -> io::Result<String> {
        move || Ok(text.to_string())
    }

    #[test]
    fn publishes_a_valid_snapshot() {
        let got = refresh(snapshot("EUR 920000\nGBP 790000")).unwrap();
        assert_eq!(got, Outcome::Published(2));
    }

    #[test]
    fn a_bad_rate_rejects_the_snapshot_at_its_line() {
        let got = refresh(snapshot("EUR 920000\nGBP 79x000"));
        assert!(
            matches!(got, Ok(Outcome::Rejected { line: 2 })),
            "expected Ok(Rejected {{ line: 2 }}), got {got:?}"
        );
    }

    #[test]
    fn a_line_without_a_rate_rejects_the_snapshot_at_its_line() {
        let got = refresh(snapshot("EUR 920000\nGBP 790000\nJPY"));
        assert!(
            matches!(got, Ok(Outcome::Rejected { line: 3 })),
            "expected Ok(Rejected {{ line: 3 }}), got {got:?}"
        );
    }

    #[test]
    fn a_fetch_failure_is_an_error_with_context_and_its_cause() {
        let err = refresh(|| Err(io::Error::from(io::ErrorKind::TimedOut))).unwrap_err();
        assert_eq!(format!("{err:#}"), "fetching the rates snapshot: timed out");
        assert_eq!(
            err.downcast_ref::<io::Error>().map(io::Error::kind),
            Some(io::ErrorKind::TimedOut),
            "the io::Error should still be there to downcast"
        );
    }

    #[test]
    fn parse_rates_returns_a_typed_error_that_knows_its_line() {
        let err: RatesError = parse_rates("EUR 920000\nGBP").unwrap_err();
        assert_eq!(err.line(), 2);
        assert_eq!(err.to_string(), "line 2: expected `<CODE> <rate>`");
    }

    #[test]
    fn a_bad_rate_keeps_the_parse_error_as_its_source() {
        let err: RatesError = parse_rates("EUR 9x").unwrap_err();
        assert_eq!(err.line(), 1);
        assert_eq!(err.to_string(), "line 1: invalid rate");
        assert!(
            err.source().is_some_and(|s| s.is::<ParseIntError>()),
            "the ParseIntError should be the source, got {err:?}"
        );
    }

    #[test]
    fn the_parse_error_can_cross_threads_and_into_anyhow() {
        fn assert_bounds<E: Error + Send + Sync + 'static>(_: &E) {}
        assert_bounds(&parse_rates("EUR").unwrap_err());
    }
hints:
  - "Who branches on a parse failure? `refresh` does, and so does the reconciliation job. That makes `parse_rates` library-like: it returns a type they can match, and `refresh` stays on anyhow."
  - "Two variants, `Shape { line }` and `Rate { line, source: ParseIntError }`, plus a `line()` that matches both, is enough. `#[non_exhaustive]` is worth adding: the other crate matches on it."
  - "In `refresh`, `match parse_rates(&text)` gives you the `RatesError` itself: `Err(e) => Ok(Outcome::Rejected { line: e.line() })`."
time_limit_ms: 3000
```

```exercise
id: context-not-map-err
title: "Make it idiomatic: write the settings loader the way anyhow is meant to be used"
prompt: |
  `load` works and every test passes: its errors read as a chain under `{:#}` and keep their typed
  causes. But it builds every layer by hand. A reviewer asks for anyhow's vocabulary: add context
  with `.context()` or `.with_context()` instead of `map_err`, build context strings lazily (no
  `.context(format!(..))`, which formats on every call, failure or not), return early with
  `bail!` (or `ensure!` for a check) instead of `return Err(anyhow!(..))`, and turn a missing
  `Option` into an error with `.context()` instead of `ok_or`/`ok_or_else`. Use `let ... else`
  where a `match` only binds or returns.

  Done when the tests still pass, clippy is quiet with `manual_let_else` added, and none of
  `map_err`, `.context(format!`, `return Err(anyhow!` or `ok_or` is left.
languages: [rust]
starter:
  rust: |
    use anyhow::{Result, anyhow};
    use std::io;

    /// Where settings files come from (a configuration service, in production).
    pub trait Source {
        fn fetch(&self, name: &str) -> io::Result<String>;
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Settings {
        pub workers: u32,
        pub queue: String,
    }

    /// Fetches and parses the settings file `name`.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be fetched or is not valid.
    pub fn load(source: &impl Source, name: &str) -> Result<Settings> {
        let text = source
            .fetch(name)
            .map_err(|e| anyhow::Error::new(e).context(format!("fetching settings `{name}`")))?;
        parse(&text).map_err(|e| e.context(format!("parsing settings `{name}`")))
    }

    fn parse(text: &str) -> Result<Settings> {
        let mut workers = None;
        let mut queue = None;
        for (i, line) in text.lines().enumerate() {
            let n = i + 1;
            let (key, value) = match line.split_once('=') {
                Some(pair) => pair,
                None => return Err(anyhow!("line {n}: expected `key = value`")),
            };
            match key.trim() {
                "workers" => {
                    let parsed = value.trim().parse::<u32>().map_err(|e| {
                        anyhow::Error::new(e)
                            .context(format!("line {n}: `workers` must be a whole number"))
                    })?;
                    workers = Some(parsed);
                }
                "queue" => queue = Some(value.trim().to_string()),
                other => return Err(anyhow!("line {n}: unknown key `{other}`")),
            }
        }
        let workers = workers.ok_or_else(|| anyhow!("`workers` is not set"))?;
        if workers == 0 {
            return Err(anyhow!("`workers` must be at least 1"));
        }
        let queue = queue.ok_or_else(|| anyhow!("`queue` is not set"))?;
        Ok(Settings { workers, queue })
    }
test_file:
  rust: |
    use exercise::*;
    use std::io;
    use std::num::ParseIntError;

    /// A source holding one file, `worker.conf`, or failing with a fixed error.
    struct One(Result<&'static str, io::ErrorKind>);

    impl Source for One {
        fn fetch(&self, name: &str) -> io::Result<String> {
            assert_eq!(
                name, "worker.conf",
                "load should fetch the name it was given"
            );
            self.0.map(String::from).map_err(io::Error::from)
        }
    }

    fn chain(text: &'static str) -> String {
        let err = load(&One(Ok(text)), "worker.conf").unwrap_err();
        format!("{err:#}")
    }

    #[test]
    fn loads_valid_settings() {
        let got = load(&One(Ok("workers = 4\nqueue = orders")), "worker.conf").unwrap();
        let want = Settings {
            workers: 4,
            queue: "orders".to_string(),
        };
        assert_eq!(got, want);
    }

    #[test]
    fn a_fetch_failure_reads_as_a_chain_and_keeps_the_io_error() {
        let err = load(&One(Err(io::ErrorKind::TimedOut)), "worker.conf").unwrap_err();
        assert_eq!(format!("{err}"), "fetching settings `worker.conf`");
        assert_eq!(
            format!("{err:#}"),
            "fetching settings `worker.conf`: timed out"
        );
        assert_eq!(
            err.downcast_ref::<io::Error>().map(io::Error::kind),
            Some(io::ErrorKind::TimedOut),
            "the io::Error should still be there to downcast"
        );
    }

    #[test]
    fn a_bad_number_names_its_line_and_keeps_the_parse_error() {
        let err = load(&One(Ok("queue = orders\nworkers = four")), "worker.conf").unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            "parsing settings `worker.conf`: line 2: `workers` must be a whole number: invalid digit found in string"
        );
        assert!(
            err.downcast_ref::<ParseIntError>().is_some(),
            "the ParseIntError should still be there to downcast"
        );
    }

    #[test]
    fn a_line_without_an_equals_sign_is_reported() {
        assert_eq!(
            chain("workers = 4\nqueue orders"),
            "parsing settings `worker.conf`: line 2: expected `key = value`"
        );
    }

    #[test]
    fn an_unknown_key_is_reported() {
        assert_eq!(
            chain("workers = 4\nqueue = orders\ncolour = blue"),
            "parsing settings `worker.conf`: line 3: unknown key `colour`"
        );
    }

    #[test]
    fn a_missing_key_is_reported() {
        assert_eq!(
            chain("workers = 4"),
            "parsing settings `worker.conf`: `queue` is not set"
        );
    }

    #[test]
    fn zero_workers_is_rejected() {
        assert_eq!(
            chain("workers = 0\nqueue = orders"),
            "parsing settings `worker.conf`: `workers` must be at least 1"
        );
    }
lints: [clippy::manual_let_else]
forbid:
  - pattern: '\.map_err\('
    message: "Add context with `.context(..)` or `.with_context(|| ..)`: it keeps the error as the source in one call."
  - pattern: '\.context\(\s*format!'
    message: "`.context(format!(..))` builds the string even when nothing failed. Use `.with_context(|| format!(..))`."
  - pattern: 'return\s+Err\s*\(\s*anyhow!'
    message: "Return early with `bail!(..)`, or `ensure!(condition, ..)` for a check."
  - pattern: '\.ok_or(?:_else)?\('
    message: "anyhow's `Context` trait works on `Option` too: `.context(\"`queue` is not set\")?`."
hints:
  - "`use anyhow::{Context, Result, bail, ensure};` brings in the trait and the macros."
  - "`.with_context(|| format!(\"fetching settings `{name}`\"))` works on the `io::Result` and on the `anyhow::Result` that `parse` returns."
  - "`let Some((key, value)) = line.split_once('=') else { bail!(..) };` replaces the `match`."
time_limit_ms: 3000
```

## Senior signals

- You place the typed/opaque boundary by asking who branches on a failure, and you can do it inside one service, layer by layer.
- You write context as what was being attempted, add it where you know something the error does not, and never repeat the inner message.
- You can say what `{}`, `{:#}`, `{:?}` and `{:#?}` print for an `anyhow::Error`, and which one belongs in a log line.
- You know an `anyhow::Error` is one word, costs about one allocation, and costs a stack walk per error when `RUST_BACKTRACE` or `RUST_LIB_BACKTRACE` is set, and you know how to keep panic backtraces without error backtraces.
- You treat a decision made by `downcast_ref` as a design smell and move it to where the type is still known.
- You know what `main` returning `Err` prints and exits with, and when to return `ExitCode` instead.
- You can compare anyhow, eyre and color-eyre, snafu, `Box<dyn Error + Send + Sync>` and miette on context, reports and fit, and say which you would pick for a service, a CLI and a compiler.

## Check yourself

```quiz
- q: |-
    What does the last line print?

    ```rust
    use anyhow::{Context, Result};

    fn port(raw: &str) -> Result<u16> {
        raw.parse::<u16>().context("parsing the port")
    }

    fn main() {
        let err = port("80a").context("loading configuration").unwrap_err();
        println!("{err}");
    }
    ```
  options: ["`loading configuration`", "`loading configuration: parsing the port: invalid digit found in string`", "`invalid digit found in string`", "`Error: loading configuration` followed by a `Caused by:` list"]
  answer: 0
  explanation: >-
    Display ({}) prints only the outermost layer of an anyhow::Error, here the last context added. {:#} prints the whole chain joined with colons, and {:?} prints the "Caused by:" report that main shows when it returns Err. Logging with {} is how alerts end up saying only "loading configuration".
- q: |-
    A CLI's `main` returns `anyhow::Result<()>` and fails at `.context("loading configuration")` on a missing file. What does the process do?
  options: ["Prints `Error: loading configuration` and a `Caused by:` list to stderr, exits with status 1", "Prints `loading configuration: No such file or directory` to stdout, exits with status 0", "Panics with the error's message and exits with status 101", "Prints the error's `Display` form to stderr, exits with status 2"]
  answer: 0
  explanation: >-
    The standard library implements Termination for Result<T, E: Debug>: on Err it writes "Error: " and the Debug form to stderr and returns EXIT_FAILURE, which is 1 on Linux. anyhow's Debug is the multi-line report with the cause chain (and a backtrace when enabled). Status 101 is a panic in the main thread, which this is not.
- q: |-
    Which line would a reviewer ask to change first?

    ```rust
    use anyhow::{Context, Result, anyhow, ensure};
    use std::{fs, path::Path};

    #[derive(serde::Deserialize)]
    pub struct Settings { pub workers: u32 }

    pub fn load(path: &Path) -> Result<Settings> {
        let text = fs::read_to_string(path)
            .context(format!("reading {}", path.display()))?;         // 1
        let settings: Settings = serde_json::from_str(&text)
            .map_err(|e| anyhow!("parsing settings: {e}"))?;           // 2
        ensure!(settings.workers > 0, "`workers` must be at least 1"); // 3
        Ok(settings)
    }
    ```
  options: ["Line 1: `context` with a `format!` should be `with_context`", "Line 2: it flattens the parser's error into text, losing the cause", "Line 3: `ensure!` should be an `if` with `return Err(anyhow!(…))`", "None: all three produce the same `{:#}` chain"]
  answer: 1
  explanation: >-
    anyhow!("…: {e}") turns the parser's error into a string, so it can no longer be downcast and the chain is fixed text; .context("parsing settings") keeps it as the source. Line 1 is also worth a comment, since format! runs on every successful call (about 22 ns here against under 1 ns for with_context), but it loses nothing. ensure! is exactly the idiomatic form of that check.
- q: |-
    What does this print?

    ```rust
    use anyhow::Context;
    use std::io;

    #[derive(Debug, thiserror::Error)]
    #[error("could not fetch rates")]
    pub struct FetchError(#[source] io::Error);

    fn main() {
        let inner = io::Error::from(io::ErrorKind::TimedOut);
        let err = Err::<(), _>(FetchError(inner)).context("refreshing rates").unwrap_err();
        print!("{} ", err.downcast_ref::<FetchError>().is_some());
        println!("{}", err.downcast_ref::<io::Error>().is_some());
    }
    ```
  options: ["`true false`", "`true true`", "`false true`", "`false false`"]
  answer: 0
  explanation: >-
    anyhow guarantees that after context C is attached to an error E, the result downcasts to C or E, so FetchError is found. The io::Error is FetchError's own source, a level anyhow did not create, and downcast_ref does not walk the source() chain; err.chain().find_map(|e| e.downcast_ref::<io::Error>()) would find it. Decisions that depend on this are fragile, which is why they belong where the type is still known.
- q: >-
    A service's `inventory` module exposes `pub fn reserve(sku, qty) -> anyhow::Result<Reservation>`. The HTTP handler must answer 409 when stock is insufficient and 404 for an unknown SKU, and does it with `err.to_string().contains("insufficient")`. What should change?
  options: ["`reserve` should return a typed error with variants the handler matches on", "The handler should use `downcast_ref::<String>()` instead of `to_string()`", "`reserve` should add `.context(\"409\")` so the handler can read the status", "Nothing: anyhow is right because this is application code"]
  answer: 0
  explanation: >-
    The handler branches on the failure, so the layer below it is library-like whatever crate it lives in: give reserve an error type with InsufficientStock and UnknownSku variants and match on them. String matching breaks the day someone rewords a message, a downcast to String is the same check with extra steps, and putting HTTP codes into domain errors mixes layers. "Application code" is the wrong test; who branches is the right one.
- q: >-
    With `RUST_BACKTRACE=1` set for better panic reports, a service creates about 5,000 `anyhow::Error`s a second on an expected failure path. Roughly what changed, going by this lesson's measurements?
  options: ["Each error now costs about 1 µs instead of about 15 ns, plus a one-off symbolisation when one is first printed", "Nothing: anyhow only captures backtraces when `RUST_LIB_BACKTRACE=1` is set", "Each error now costs about 15 ns instead of 1 ns, which is negligible at this rate", "Errors now unwind the stack like panics, so each one costs as much as a caught panic"]
  answer: 0
  explanation: >-
    RUST_BACKTRACE=1 enables error backtraces too unless RUST_LIB_BACKTRACE=0 is set, and capturing one cost about 1.1 µs against 15 ns without (about 5 ms of CPU a second at this rate), and the first {:?} of an error with a backtrace took about a third of a second to symbolise. Nothing unwinds: capturing walks the stack and returns. Set RUST_LIB_BACKTRACE=0 to keep panic backtraces only.
```
