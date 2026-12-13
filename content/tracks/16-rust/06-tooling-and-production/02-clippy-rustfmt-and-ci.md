---
slug: clippy-rustfmt-and-ci
title: "Clippy, rustfmt and CI: lint levels, warnings as errors, and doc tests that keep docs honest"
description: Configure rustfmt and clippy the way maintained Rust projects do, set lint levels in the right place and predict which one wins, deny warnings in CI without breaking anyone's build, pick the pedantic lints worth their noise, treat doc examples as tests, and assemble a CI pipeline modelled on this app's own.
minutes: 50
difficulty: medium
tags: [rust, clippy, rustfmt, lints, ci, rustdoc, doc-tests, languages]
---
A Python team's quality gate is usually a `pre-commit` file: `black` for formatting, `ruff` with a long `select` list (or `select = ["ALL"]` and a longer `ignore` list), `mypy --strict`. Each tool has dozens of options, and each team's `pyproject.toml` encodes years of arguments about them.

The first Rust library such a team writes carries that over. A `rustfmt.toml` with fifteen options, and this at the top of `lib.rs`, because strictness was the point of the Python set-up:

```rust
//! Retry policies for calls to flaky services.
#![deny(warnings)]
#![deny(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]
```

On an 88-line file (the retry library used later in this lesson, about half of it doc comments), clippy 1.98.1 stops with 17 errors from 12 different lints. Two of them:

```text
error: `clippy::restriction` is not meant to be enabled as a group
 --> src/lib.rs:3:57
  |
3 | #![deny(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]
  |                                                         ^^^^^^^^^^^^^^^^^^^
  |
  = help: enable the restriction lints you need individually
```

```text
error: missing `return` statement
  --> src/lib.rs:29:9
   |
29 |         Backoff { base, cap }
   |         ^^^^^^^^^^^^^^^^^^^^^
   |
   = note: `#[deny(clippy::implicit_return)]` implied by `#[deny(clippy::restriction)]`
help: add `return` as shown
```

Add the `return` and the default `needless_return` lint fires instead: the restriction group contains lints that contradict the rest of clippy on purpose, because each exists for some project's house rule. The others include `missing_inline_in_public_items`, `min_ident_chars` and `arbitrary_source_item_ordering`. A week later, the code is full of `#[allow(clippy::…)]` without a word of explanation, and a reviewer leaves four comments.

1. **`#![deny(warnings)]` in the source.** The day a new Rust release adds a warning, this crate stops compiling for everyone who builds it from source, including the team on its next toolchain update. Deny warnings in CI instead.
2. **Whole groups switched on.** Clippy's README says the `restriction` category "should, *emphatically*, not be enabled as a whole", and `nursery` holds lints still under development. Choose lints one at a time.
3. **`#[allow]` with no reason.** Nobody can tell a false positive from a shortcut, and nothing removes the attribute when the code changes. Use `#[expect(…, reason = "…")]`.
4. **A fifteen-key `rustfmt.toml`.** Every option is a difference from every other Rust codebase a new hire has read.

## rustfmt: one style, barely configured

rustfmt implements the Rust style guide, and the community has largely agreed to stop arguing: most projects have no `rustfmt.toml`, and most of the rest set a line width and the edition. This repository's file is typical:

```toml repo:rustfmt.toml
edition = "2024"
max_width = 120
use_small_heuristics = "Max"
```

`edition` tells a bare `rustfmt` invocation how to parse (`cargo fmt` reads it from `Cargo.toml`); `max_width` raises the line limit from 100; `use_small_heuristics = "Max"` lets short constructs (struct literals, call chains) use the full width before breaking. Anything beyond that makes your code look unlike the rest of the ecosystem, and several of rustfmt's other options are unstable, usable only with a nightly toolchain.

CI runs `cargo fmt --all -- --check` (this repository) or `cargo fmt --check`, which prints a diff and exits with status 1 instead of rewriting files:

```text
Diff in /…/fmtdemo/src/lib.rs:1:
-pub fn total(prices: &[u64], discount: u64) -> u64 { prices.iter().sum::<u64>().saturating_sub(discount) }
+pub fn total(prices: &[u64], discount: u64) -> u64 {
+    prices.iter().sum::<u64>().saturating_sub(discount)
+}
```

`#[rustfmt::skip]` on an item leaves it alone. Use it for a table whose alignment carries meaning (a matrix literal, a lookup table laid out in columns) and nowhere else.

## Lint levels, and where they are set

A lint has one of five levels in source. The Rust Reference's "Lint check attributes" defines them: `allow` (not reported), `expect` (the lint must fire here; if it does not, `unfulfilled_lint_expectations` warns), `warn`, `deny` (an error), and `forbid` (an error that nothing later can lower). Every attribute accepts a `reason`, which the compiler prints with the diagnostic. `expect` and `reason` were stabilised together in Rust 1.81, and the release announcement names the use case: silencing a lint for a known reason, such as a false positive, in a way that cleans itself up.

There are three places to set a level, and they combine.

- **`Cargo.toml`**: a `[lints]` table per package, or `[workspace.lints]` inherited with `[lints] workspace = true` (both since Cargo 1.74, which also rebuilds when they change). Cargo turns them into command-line flags, ordered by `priority`, so a group can be set low and single lints above it: `pedantic = { level = "warn", priority = -1 }` then `must_use_candidate = "allow"`.
- **Crate and item attributes**: `#![warn(missing_docs)]` at the top of `lib.rs`, `#[expect(…)]` on one function.
- **The command line**: `cargo clippy -- -D warnings`, or `RUSTFLAGS`.

Which one wins is the part people get wrong. Command-line flags (including those Cargo generates from `[lints]`) set the starting level; attributes in the source are applied after them, from the crate root inwards, and override them, unless the level is `forbid`. Here the manifest says `dbg_macro = "deny"`:

```rust
#[allow(clippy::dbg_macro)]
pub fn total(prices: &[u64]) -> u64 {
    dbg!(prices.iter().sum())
}

#[expect(clippy::needless_pass_by_value, reason = "the caller hands over the Vec")]
pub fn count(items: &[String]) -> usize {
    items.len()
}
```

`cargo clippy -- -W clippy::needless_pass_by_value` reports only the second function, because its expectation no longer holds after someone changed `Vec<String>` to `&[String]`:

```text
warning: this lint expectation is unfulfilled
 --> src/lib.rs:6:10
  |
6 | #[expect(clippy::needless_pass_by_value, reason = "the caller hands over the Vec")]
  |          ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
  |
  = note: the caller hands over the Vec
  = note: `#[warn(unfulfilled_lint_expectations)]` on by default
```

The `dbg!` passes silently: the `#[allow]` beat the manifest's `deny`, and it beats `cargo clippy -- -D clippy::dbg_macro` too. Only `-F` (forbid) on the command line holds:

```text
error[E0453]: allow(clippy::dbg_macro) incompatible with previous forbid
 --> src/lib.rs:1:9
  |
1 | #[allow(clippy::dbg_macro)]
  |         ^^^^^^^^^^^^^^^^^ overruled by previous forbid
  |
  = note: `forbid` lint level was set on command line (`-F clippy::dbg_macro`)
```

So `-D warnings` in CI makes warnings fail the build, but it does not stop anyone writing `#[allow]`: review does that, helped by clippy's `allow_attributes_without_reason` (restriction), which demands a `reason`, and `allow_attributes`, which bans `allow` in favour of `expect`. The exercises on this platform are judged the same way a strict CI would judge them, with one difference: the judge does not accept allow attributes, so a lint can only be satisfied by changing the code. Every Rust exercise in this track has run clippy's default lints plus the named lints its gate needed.

## Clippy's groups and `clippy.toml`

Clippy's README sorts its lints into groups:

| Group | What it holds (the README's words) | Default |
|---|---|---|
| `correctness` | code that is outright wrong or useless | deny |
| `suspicious` | code that is most likely wrong or useless | warn |
| `style` | code that should be written in a more idiomatic way | warn |
| `complexity` | code that does something simple but in a complex way | warn |
| `perf` | code that can be written to run faster | warn |
| `pedantic` | lints which are rather strict or have occasional false positives | allow |
| `restriction` | lints which prevent the use of language and library features | allow |
| `nursery` | new lints that are still under development | allow |
| `cargo` | lints for the cargo manifest | allow |

`clippy::all` is the first five. On clippy 1.98.1 they hold 489 lints; `pedantic` has 143, `restriction` 132 and `nursery` 53. Lints move between groups across releases (`module_name_repetitions` is in `restriction` now; `redundant_clone` sits in `nursery`), which is one more reason to name lints rather than groups when you raise them.

`clippy.toml` (or `.clippy.toml`) configures lints; it cannot change their levels. The keys that matter most, from clippy's "Lint Configuration" page:

- **`msrv`**: lints that would suggest an API newer than this version stay quiet (about seventy, including `manual_let_else`). It defaults to the `rust-version` in `Cargo.toml`, which is one more reason to declare one.
- **`avoid-breaking-exported-api`** (default `true`): lints whose fix would change a public signature (`unnecessary_wraps`, `wrong_self_convention`, `trivially_copy_pass_by_ref` and others) skip public items.
- **Test exemptions**: `allow-unwrap-in-tests`, `allow-expect-in-tests`, `allow-print-in-tests`, `allow-dbg-in-tests`. The [errors-as-values lesson](/learn/rust/errors-and-types/errors-as-values) used the first so that `unwrap_used` applies to production code only.
- **Thresholds**: `too-many-lines-threshold` (100), `cognitive-complexity-threshold` and friends.
- **`disallowed-methods` and `disallowed-types`**: a project's own bans with a reason and a replacement. rust-analyzer bans `std::collections::HashMap` in favour of `FxHashMap`; Cargo bans `std::env::var` in favour of its own configuration lookup.

When a lint is wrong about your code, there are three honest responses, in order of scope: `#[expect(clippy::lint, reason = "…")]` on the one item; turning the lint off in `[workspace.lints]` with a comment saying why (rust-analyzer's table has fourteen such lines, such as `useless_asref = "allow"` under "Has a bunch of false positives"); and a minimal reproduction filed on clippy's issue tracker, which is how false positives get fixed.

## Warnings are errors in CI, not in the source

Every warning should fail CI, or warnings accumulate until nobody reads them. The question is where to say so. The Rust Design Patterns book lists [`#![deny(warnings)]`](https://rust-unofficial.github.io/patterns/anti_patterns/deny-warnings.html) as an anti-pattern: with it, a crate author "opts out of Rust's famed stability", because new compiler versions add lints and deprecate APIs, and either can turn a warning-free crate into one that does not compile. Cargo limits the damage for crates.io and Git dependents (the Cargo Book's `[lints]` section notes that it caps lints from non-path dependencies with `--cap-lints`), so the people who break are the ones building your source as their own: your team after a toolchain update, a project that vendors your crate as a path dependency, distribution packagers building the crate itself, and anyone bisecting an old commit with a new compiler.

So the policy goes in CI, and there are three ways to write it.

| How | Applies to | Cost |
|---|---|---|
| `RUSTFLAGS: -D warnings` | Every rustc invocation in the job: build, test, clippy | Changes every crate's fingerprint: one full rebuild, and a second set of artefacts beside any built without it |
| `cargo clippy -- -D warnings` | Workspace crates, in that one command | None |
| `CARGO_BUILD_WARNINGS=deny` (Cargo 1.97 and later) | Every Cargo command; warnings replayed from cache count too | None |

Measured on the small workspace from the [workspaces lesson](/learn/rust/tooling-and-production/cargo-workspaces-and-features) after a warm `cargo clippy`: adding `-- -D warnings` or `CARGO_BUILD_WARNINGS=deny` took 0.17 s; setting `RUSTFLAGS="-D warnings"` recompiled all 73 packages in 5.8 s. Switching back cost nothing, because Cargo kept both sets of artefacts. On this repository's 534-package workspace it would be a full cold build, paid every time local and CI flags disagree.

This repository sets `RUSTFLAGS` for the whole workflow:

```yaml repo:.github/workflows/ci.yml
env:
  CARGO_TERM_COLOR: always
  RUSTFLAGS: -D warnings
```

Every step uses the same flags, so the CI cache stays consistent, and test code and build scripts are held to the same standard as library code. The cost lands on developers: `make check` runs `cargo clippy --workspace --all-targets -- -D warnings` without `RUSTFLAGS`, so the artefacts it builds are not the ones CI builds, and a developer who exports `RUSTFLAGS` to reproduce CI recompiles everything. With Cargo 1.97's `build.warnings`, `CARGO_BUILD_WARNINGS=deny` gives the same strictness without touching fingerprints, and is what this course recommends for new pipelines.

### When stable moves under you

A CI that floats on stable meets every new lint the day it ships. Usually that is a handful of warnings, fixed in a commit titled "clippy 1.NN". Sometimes it is worse. While this track was being written, this repository's CI moved to Rust 1.100.1, whose cargo stores intermediate build artefacts in a new directory layout (the changelog says plainly that the layout "is not a stable interface"). A script that prepares the exercise builder's workspace walked `target/<triple>/release/deps/`, found it missing, and failed; the builder itself passed both old and new paths to rustc. The fix read artefact paths from Cargo's JSON messages, the supported interface, instead of the directory layout, and a separate commit pinned the toolchain that judges learners' code. The lesson the repository drew is the [workspaces lesson](/learn/rust/tooling-and-production/cargo-workspaces-and-features)'s: pin what must match production; float what you want early warning on. Some projects pin clippy alone: Tokio's CI pins its clippy job to a named Rust release, so new lints arrive when someone bumps it.

## Which pedantic and restriction lints teams adopt

Four well-known projects, read from their manifests and CI files in December 2026:

| Project | Where | What it enables beyond the defaults |
|---|---|---|
| Tokio | crate attributes in `tokio/src/lib.rs`; `RUSTFLAGS: -Dwarnings` in CI | rustc's `missing_docs`, `missing_debug_implementations`, `rust_2018_idioms`, `unreachable_pub` (warn); `unused_must_use`, `unsafe_op_in_unsafe_fn` (deny). Clippy: defaults only, with four lints allowed (`cognitive_complexity`, `large_enum_variant`, `module_inception`, `needless_doctest_main`) |
| ripgrep | crate attributes | `#![deny(missing_docs)]` in several of its library crates; CI checks formatting and builds docs with `RUSTDOCFLAGS: -D warnings`; no clippy configuration |
| rust-analyzer | `[workspace.lints]`, `clippy.toml`, CI flags | rustc's `unreachable_pub`, `unused_lifetimes`, `elided_lifetimes_in_paths` and three more; clippy's `perf` and `correctness` at deny; restriction lints `dbg_macro`, `todo`, `print_stdout`, `print_stderr` (CI raises these four to deny), `rc_buffer` and `str_to_string`; fourteen lints allowed, most with a comment |
| Cargo | `[workspace.lints]`, `clippy.toml` | Turns *off* everything but `correctness`, then enables `dbg_macro`, `print_stdout`, `print_stderr`, `disallowed_methods`, `disallowed_types`, `self_named_module_files` and `inconsistent_struct_constructor`; `allow-print-in-tests` and `allow-dbg-in-tests` |

None of the four enables `pedantic` as a group. What they share is short: documentation required on public items, no leftover `dbg!` or `print!` in library code, and project-specific bans through `disallowed_*`.

On this repository's `ascend-core` crate, which has never been linted with pedantic, `cargo clippy -W clippy::pedantic` reports 400 warnings from 31 lints in its 13,653 lines (clippy 1.98.1). Two lints are 57% of them: `missing_errors_doc` (134) and `must_use_candidate` (93); then `format_push_string` (31), `wildcard_imports` (20) and `cast_possible_truncation` (15). That is the realistic cost of turning the group on in an existing codebase, and why teams pick lints instead.

This course's starter set, with the reason for each and how noisy it is on existing code:

| Lint | Group | Why | Noise |
|---|---|---|---|
| `unwrap_used` (with `allow-unwrap-in-tests`) | restriction | Forces a decision at each potential panic; the [errors-as-values lesson](/learn/rust/errors-and-types/errors-as-values) argues it | Medium |
| `dbg_macro`, `todo`, `print_stdout`, `print_stderr` | restriction | Leftovers that should never ship in a library | Low |
| `allow_attributes_without_reason` | restriction | Every exception explains itself | Low |
| `missing_errors_doc`, `missing_panics_doc` | pedantic | The API Guidelines' C-FAILURE, enforced | Medium |
| `needless_pass_by_value` | pedantic | Signatures that take ownership they do not use | Low |
| `cast_possible_truncation`, `cast_sign_loss` | pedantic | `as` casts that silently lose data | High in numeric code |
| `redundant_clone` | nursery | Clones whose source is never used again | Low; occasional false positives |
| `uninlined_format_args`, `redundant_closure_for_method_calls`, `manual_let_else` | pedantic | Shorter idiomatic forms, machine-fixable with `cargo clippy --fix` | Medium, all mechanical |
| `must_use_candidate` | pedantic | Pure functions whose result should not be dropped | High: try it, then decide |

## rustdoc is tooling too

`///` comments are Markdown, rendered by `cargo doc` into the HTML that docs.rs serves. Three features make them part of the quality gate rather than prose.

**Intra-doc links**: ``[`Backoff::delay`]`` links to that item and is resolved by the compiler, so a rename that breaks it is a warning (`rustdoc::broken_intra_doc_links`). **`missing_docs`** (a rustc lint, allow by default) warns on every public item without documentation; Tokio and ripgrep turn it on. And **doc tests**: every fenced code block in a doc comment is compiled and run by `cargo test --doc` as if it were an integration test of your crate. The Rust Programming Language's chapter 14 calls this "Documentation Comments as Tests". The rustdoc book's attributes control how:

```rust
    /// The wait before retry number `attempt` (0 is the first retry).
    ///
    /// ```
    /// # use retry::Backoff;
    /// # use std::time::Duration;
    /// let b = Backoff::new(Duration::from_millis(100), Duration::from_secs(1));
    /// assert_eq!(b.delay(0), Duration::from_millis(100));
    /// assert_eq!(b.delay(3), Duration::from_millis(800));
    /// assert_eq!(b.delay(10), Duration::from_secs(1)); // capped
    /// ```
    ///
    /// A `Backoff` is a value, not a timer: nothing here sleeps.
    ///
    /// ```compile_fail
    /// # use retry::Backoff;
    /// # use std::time::Duration;
    /// let b = Backoff::new(Duration::from_millis(100), Duration::from_secs(1));
    /// b.sleep(0); // there is no such method
    /// ```
```

Lines starting with `# ` are compiled but hidden from the rendered page. `compile_fail` passes only if the block fails to compile, which documents what the API rules out. `should_panic` passes only if the block panics (the `# Panics` example of `Backoff::new`). `no_run` compiles but does not run, for examples that touch the network or the file system:

```rust
/// Calls `op` until it succeeds or `retries` retries have failed, sleeping
/// [`Backoff::delay`] between attempts.
///
/// # Errors
///
/// Returns the last error if every attempt fails.
///
/// ```no_run
/// # use retry::{Backoff, retry};
/// # use std::time::Duration;
/// let policy = Backoff::new(Duration::from_millis(100), Duration::from_secs(2));
/// let body = retry(policy, 5, || std::fs::read_to_string("/etc/flaky.conf"))?;
/// # Ok::<(), std::io::Error>(())
/// ```
```

The last hidden line makes `?` work: a doc test is wrapped in a `main` that returns `()` unless the block ends with an `Ok` that names the error type. `cargo test --doc` on the whole file:

```text
running 3 tests
test src/lib.rs - retry (line 64) - compile ... ok
test src/lib.rs - Backoff::delay (line 33) ... ok
test src/lib.rs - Backoff::new (line 20) - should panic ... ok

test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s


running 1 test
test src/lib.rs - Backoff::delay (line 44) - compile fail ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.16s

all doctests ran in 0.88s; merged doctests compilation took 0.70s
```

Edition 2024 merges doc tests into one binary where it can (the last line), which makes them much cheaper to compile than the one binary per example of earlier editions. The fourth attribute, `ignore`, skips the block entirely, and it is how documentation rots: an example marked `ignore` while the function was a stub is never run again, and the function drifts away from it. The second exercise below is that bug.

`cargo doc --no-deps` with `RUSTDOCFLAGS="-D warnings"` belongs in CI beside the tests (ripgrep runs exactly that). With a renamed method and an undocumented function under `#![warn(missing_docs)]`:

```text
error: missing documentation for a function
  --> src/lib.rs:89:1
   |
89 | pub fn default_policy() -> Backoff {
   | ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
   |
   = note: `-D missing-docs` implied by `-D warnings`

error: unresolved link to `Backoff::jittered_delay`
  --> src/lib.rs:58:7
   |
58 | /// [`Backoff::jittered_delay`] between attempts.
   |       ^^^^^^^^^^^^^^^^^^^^^^^ the struct `Backoff` has no field or associated item named `jittered_delay`
   |
   = note: `-D rustdoc::broken-intra-doc-links` implied by `-D warnings`
```

## Other checks worth a CI minute

- **Unused dependencies**: `cargo machete` (fast, reads source text, occasional false positives) or `cargo udeps` (exact, needs nightly). Cargo's lint list now documents an `unused_dependencies` lint of its own, and rust-analyzer's manifest already sets its level.
- **Semver**: `cargo semver-checks` compares a library's public API with its last release and fails on an unannounced breaking change; the [modules and semver lesson](/learn/rust/traits-and-api-design/modules-visibility-and-semver) covers it.
- **Feature combinations**: `cargo hack`, from the workspaces lesson.
- **Miri** runs tests in an interpreter that detects undefined behaviour in `unsafe` code; the [unsafe and FFI lesson](/learn/rust/tooling-and-production/unsafe-and-ffi) shows it. Tokio runs it in three CI jobs.
- **Spelling**: `typos`, which rust-analyzer's CI runs over the whole repository.
- **Supply chain**: `cargo audit` or `cargo deny`, from the workspaces lesson.

## A CI recipe

This repository's Rust job, trimmed to the steps any Rust project needs, runs formatting, clippy and tests in that order (cheapest failure first) after installing the toolchain and restoring `Swatinem/rust-cache`:

```yaml repo:.github/workflows/ci.yml
      - run: cargo fmt --all -- --check
      - run: cargo clippy --workspace --all-targets
```

A pipeline for a library you could start from, with an MSRV job, doc tests and documentation, and the dependency audit (pin each action to a commit SHA, as this repository does, once you adopt it):

```yaml
name: CI
on:
  push: { branches: [main] }
  pull_request:
  schedule: [{ cron: "0 6 * * 1" }]   # weekly: new advisories, new lints

permissions: { contents: read }
concurrency: { group: "ci-${{ github.ref }}", cancel-in-progress: true }

env:
  CARGO_TERM_COLOR: always
  CARGO_BUILD_WARNINGS: deny          # Cargo 1.97+; RUSTFLAGS would refingerprint everything

jobs:
  check:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: dtolnay/rust-toolchain@stable
        with: { components: "rustfmt, clippy" }
      - uses: Swatinem/rust-cache@v2
      - run: cargo fmt --all --check
      - run: cargo clippy --workspace --all-targets --all-features --locked
      - run: cargo test --workspace --all-features --locked     # unit, integration and doc tests
      - run: cargo doc --workspace --no-deps --all-features   # rustdoc warnings fail too

  msrv:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: dtolnay/rust-toolchain@stable
      - uses: taiki-e/install-action@v2
        with: { tool: cargo-hack }
      - uses: Swatinem/rust-cache@v2
      - run: cargo hack check --rust-version --workspace --all-targets --ignore-private
      - run: cargo hack check --each-feature --no-dev-deps --workspace

  audit:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: taiki-e/install-action@v2
        with: { tool: cargo-deny }
      - run: cargo deny check
```

`CARGO_BUILD_WARNINGS=deny` covers `cargo doc` as well: a broken intra-doc link fails that step with `warnings are denied by build.warnings configuration`. `cargo test` runs doc tests with the rest; `cargo nextest` is faster for large suites but does not run doc tests, so a project that adopts it adds `cargo test --doc`. The `msrv` job only checks; when the oldest supported compiler must also pass the tests, run the `check` job over a `strategy.matrix` of toolchains (`stable` and the MSRV) instead. The scheduled run catches advisories and new lints on quiet weeks. An application drops the MSRV job and pins its toolchain instead.

Keeping it fast is mostly the [workspaces lesson](/learn/rust/tooling-and-production/cargo-workspaces-and-features)'s build-time work plus three CI habits: cache `~/.cargo` and `target/` (rust-cache keys on the lockfile and toolchain); run independent jobs in parallel and fail fast with the cheapest check first; and cancel superseded runs (the `concurrency` block). The [CI/CD lesson](/learn/senior-craft/software-craft/ci-cd-and-deployment) measures this repository's own pipeline, including what a cold cache costs.

## What the community settled on, and where it still argues

Settled: rustfmt with little or no configuration and a `--check` step in CI; clippy's default groups on; warnings denied in CI and not in source; `[workspace.lints]` as the place for project policy; doc tests run with the test suite.

Argued:

**Pedantic as a group.** Some teams enable `pedantic` at `warn` with a priority of -1 and allow the noisy lints one by one; the projects surveyed above pick individual lints instead. The first gets new lints automatically on each release; the second gets no surprises.

**`allow` or `expect`.** `expect` cleans up after itself and is the better default; it cannot be used where a lint fires only on some targets or feature combinations, where it would be unfulfilled on the others.

**Floating or pinned clippy.** Floating finds new lints early and breaks CI on release day; pinning (Tokio) makes upgrades deliberate.

This course's position: `[workspace.lints]` with clippy's defaults plus the starter set above, raised to `warn`; `CARGO_BUILD_WARNINGS=deny` in CI; `expect` with a `reason` for every exception, enforced with `allow_attributes_without_reason`; `missing_docs` and `cargo doc -D warnings` for libraries; a floating toolchain for application code with a weekly scheduled run, and a pinned one for anything that must match production.

## When to break the rule

- **`#![deny(…)]` for named lints in source** is fine where the lint protects soundness and will not change meaning: `#![deny(unsafe_op_in_unsafe_fn)]` (Tokio) or `#![forbid(unsafe_code)]` in a crate that must never contain it.
- **`#[rustfmt::skip]`** for tables whose layout is the documentation.
- **`#[allow]` instead of `#[expect]`** where the lint fires only under some `cfg`, with a reason.
- **`restriction` lints applied to one module**, such as `indexing_slicing` and `arithmetic_side_effects` on a parser for untrusted input, with `#![warn(…)]` at the module's top.
- **A pinned toolchain** in a library's CI when a release ships a lint bug you cannot work around, with an issue link and a date to unpin.

## How it fails in production

**Symptom: CI fails on `main` with no code change, on the Thursday of a Rust release.** Diagnosis: the floating toolchain added a warn-by-default lint, or changed tool behaviour (this repository's build-directory layout break). The first line of the log names the toolchain version. Fix: fix or `expect` the new warnings in one commit; if the break is in tooling, depend on documented interfaces (Cargo's JSON messages, not its directory layout); pin what must match production.

**Symptom: a project that vendors your library as a path dependency, or a distribution building it from source, reports that it no longer compiles, while your CI is green.** Diagnosis: `#![deny(warnings)]` in the source, and their compiler is newer than yours. Cargo's `--cap-lints` protects registry and Git dependents, not path dependencies or a crate built on its own. Fix: remove it; deny warnings in CI.

**Symptom: users report that the README's or docs.rs's example does not work.** Diagnosis: the example is marked `ignore` or `text`, or the crate's CI runs `cargo nextest` or `cargo test --lib`, so doc tests never run. Fix: remove `ignore` (use `no_run` for examples with side effects), run `cargo test --doc` in CI.

**Symptom: a field holding a byte count wraps to a small number in production on a large file.** Diagnosis: `len as u32` behind an `#[allow(clippy::cast_possible_truncation)]` added in a hurry, with no reason. Fix: `u32::try_from(len)` and an error, or a wider type; require `reason` on every `allow` so the next reader can judge whether the excuse still holds.

## What a reviewer flags

- **`#![deny(warnings)]` in `lib.rs` or `main.rs`.** Move the policy to CI.
- **A lint group enabled wholesale** (`restriction`, `nursery`, or `pedantic` with no plan). Name lints.
- **`#[allow(…)]` without `reason`.** Prefer `#[expect(…, reason = "…")]`, and ask whether the code should change instead.
- **A `rustfmt.toml` with more than a width and an edition**, or unstable options that need nightly.
- **`RUSTFLAGS` in a CI file** where `-- -D warnings` or `CARGO_BUILD_WARNINGS` would do, without knowing what it costs the cache.
- **A doc example marked `ignore`, or a public function returning `Result` with no `# Errors` section.**
- **A CI that runs `cargo test` without `--all-targets`-equivalent coverage for clippy**, so test code is never linted.

## Exercises

The exercise judge runs clippy, so these two exercises are the closest thing in this track to its CI. Doc tests do not run in the sandbox: where a documented example matters, its lines are in the test file instead.

```exercise
id: satisfy-the-pedantic-lints
title: "Make it idiomatic: pass the team's lint set by changing the code"
prompt: |
  The team has adopted a lint set for its libraries, and `report` is the first function to be
  checked against it. Every test passes; seven lints fire. Satisfy them by changing the code, the
  way a reviewer would ask:

  - `missing_errors_doc`: a public function returning `Result` says when it fails, in an
    `# Errors` section.
  - `redundant_closure_for_method_calls`: pass the method itself, not a closure that calls it.
  - `dbg_macro`, `print_stdout`, `print_stderr`: a library does not print. The report already
    tells the caller that it is empty.
  - `cast_possible_truncation`: a count does not need to be squeezed into a `u32`.
  - `needless_pass_by_value`: a helper that only reads its argument borrows it, and then the
    `clone` that fed it goes too.
  - `uninlined_format_args`: name the variables inside the format string.

  `unwrap_used` is on as well. The judge does not accept allow attributes (`#[allow]`,
  `#[expect]`): the point is to change the code. Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::BTreeMap;

    #[derive(Debug, PartialEq, Eq)]
    pub enum ReportError {
        /// The 1-based number of a line that is not `sku,quantity`.
        BadLine(usize),
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Report {
        pub skus: u32,
        pub total_units: u64,
        pub rows: Vec<String>,
    }

    /// Builds the stock report from `sku,quantity` lines. Blank lines are ignored
    /// and repeated SKUs are added up; rows come out sorted by SKU.
    pub fn report(input: &str) -> Result<Report, ReportError> {
        let mut stock: BTreeMap<String, u64> = BTreeMap::new();
        for (i, line) in input.lines().map(|l| l.trim()).enumerate() {
            if line.is_empty() {
                continue;
            }
            let Some((sku, quantity)) = line.split_once(',') else {
                return Err(ReportError::BadLine(i + 1));
            };
            let quantity: u64 = quantity
                .trim()
                .parse()
                .map_err(|_| ReportError::BadLine(i + 1))?;
            *stock.entry(sku.trim().to_string()).or_insert(0) += quantity;
        }
        dbg!(&stock);
        if stock.is_empty() {
            println!("warning: the stock report is empty");
        }
        let rows = stock
            .iter()
            .map(|(sku, quantity)| format_row(sku.clone(), *quantity))
            .collect();
        Ok(Report {
            skus: stock.len() as u32,
            total_units: stock.values().sum(),
            rows,
        })
    }

    fn format_row(sku: String, quantity: u64) -> String {
        format!("{}: {}", sku, quantity)
    }
test_file:
  rust: |
    use exercise::*;

    #[test]
    fn a_report_sums_repeated_skus_and_sorts_rows() {
        let got = report("pear,3\napple,5\npear,4\n");
        let want = Report {
            skus: 2,
            total_units: 12,
            rows: vec!["apple: 5".to_string(), "pear: 7".to_string()],
        };
        assert_eq!(got, Ok(want));
    }

    #[test]
    fn blank_lines_and_spaces_are_ignored() {
        let got = report("\n  apple , 2 \n\n").map(|r| r.rows);
        assert_eq!(got, Ok(vec!["apple: 2".to_string()]));
    }

    #[test]
    fn a_line_without_a_comma_is_reported_by_number() {
        assert_eq!(report("apple,1\npear 2\n"), Err(ReportError::BadLine(2)));
    }

    #[test]
    fn a_quantity_that_is_not_a_number_is_reported_by_number() {
        assert_eq!(report("apple,one\n"), Err(ReportError::BadLine(1)));
    }

    #[test]
    fn an_empty_input_is_an_empty_report() {
        let want = Report {
            skus: 0,
            total_units: 0,
            rows: Vec::new(),
        };
        assert_eq!(report(""), Ok(want));
    }
lints: [clippy::needless_pass_by_value, clippy::cast_possible_truncation, clippy::missing_errors_doc, clippy::uninlined_format_args, clippy::redundant_closure_for_method_calls, clippy::dbg_macro, clippy::print_stdout, clippy::print_stderr, clippy::unwrap_used]
forbid:
  - pattern: '#!?\[[^\]]*\b(?:allow|expect)\s*\('
    message: "The judge does not accept allow or expect attributes here: change the code so the lint has nothing to say."
hints:
  - "`str::trim` is a function from `&str` to `&str`, so `.map(str::trim)` replaces the closure."
  - "`skus` counts entries in a map, whose `len()` is a `usize`. The tests compare it with plain integer literals, which fit either type."
  - "If `format_row` takes `&str`, the closure can pass `sku` (a `&String`, which derefs to `&str`) and the `clone` disappears."
time_limit_ms: 3000
```

```exercise
id: make-the-docs-true-again
title: "Fix it: the documented example stopped being true"
prompt: |
  `parse_duration`'s documentation has an `# Examples` section that a teammate marked `ignore`
  while the function was a stub. Nobody removed the `ignore`, `cargo test --doc` skipped the block
  ever since, and the function drifted: four of the six documented lines are now false. The test
  file holds the example, one line per test, since doc tests do not run here.

  Make the function do what its documentation promises (the docs are the contract users read),
  and drop the `ignore` so that in a real crate `cargo test --doc` would keep it honest. Done when
  the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::time::Duration;

    #[derive(Debug, PartialEq, Eq)]
    pub enum DurationError {
        /// The input was empty.
        Empty,
        /// The input ended with a number that has no unit, as in `"1h30"`.
        MissingUnit,
        /// A character that is neither a digit nor `h`, `m` or `s`.
        UnknownUnit(char),
    }

    /// Parses a duration written as whole numbers with units `h`, `m` and `s`,
    /// such as `"1h30m"` or `"45s"`.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// use exercise::{DurationError, parse_duration};
    /// use std::time::Duration;
    ///
    /// assert_eq!(parse_duration("1h30m"), Ok(Duration::from_secs(5_400)));
    /// assert_eq!(parse_duration("2m5s"), Ok(Duration::from_secs(125)));
    /// assert_eq!(parse_duration("90s"), Ok(Duration::from_secs(90)));
    /// assert_eq!(parse_duration(""), Err(DurationError::Empty));
    /// assert_eq!(parse_duration("1h30"), Err(DurationError::MissingUnit));
    /// assert_eq!(parse_duration("3d"), Err(DurationError::UnknownUnit('d')));
    /// ```
    ///
    /// # Errors
    ///
    /// Returns a [`DurationError`] saying what is wrong with `s`.
    pub fn parse_duration(s: &str) -> Result<Duration, DurationError> {
        let mut total = 0;
        let mut number = 0;
        for c in s.chars() {
            if let Some(digit) = c.to_digit(10) {
                number = number * 10 + u64::from(digit);
                continue;
            }
            let unit = match c {
                'h' => 3_600,
                'm' => 60,
                's' => 1,
                other => return Err(DurationError::UnknownUnit(other)),
            };
            total = number * unit;
        }
        Ok(Duration::from_secs(total))
    }
test_file:
  rust: |
    // Each test is one line of the `# Examples` section of `parse_duration`'s
    // documentation: what `cargo test --doc` would run if the example were not
    // marked `ignore`.
    use exercise::{DurationError, parse_duration};
    use std::time::Duration;

    #[test]
    fn documented_example_hours_and_minutes() {
        assert_eq!(parse_duration("1h30m"), Ok(Duration::from_secs(5_400)));
    }

    #[test]
    fn documented_example_minutes_and_seconds() {
        assert_eq!(parse_duration("2m5s"), Ok(Duration::from_secs(125)));
    }

    #[test]
    fn documented_example_seconds_alone() {
        assert_eq!(parse_duration("90s"), Ok(Duration::from_secs(90)));
    }

    #[test]
    fn documented_example_empty_input() {
        assert_eq!(parse_duration(""), Err(DurationError::Empty));
    }

    #[test]
    fn documented_example_number_without_a_unit() {
        assert_eq!(parse_duration("1h30"), Err(DurationError::MissingUnit));
    }

    #[test]
    fn documented_example_unknown_unit() {
        assert_eq!(parse_duration("3d"), Err(DurationError::UnknownUnit('d')));
    }
hints:
  - "Trace `\"1h30m\"` by hand: what is `number` when the `m` arrives? Each unit should consume the number before it and start the next one from zero."
  - "`total = …` replaces what the hours contributed. Each unit adds to the total."
  - "To report a trailing number, you need to know whether digits arrived since the last unit. An `Option<u64>` for the number in progress answers that, and `take()` resets it."
time_limit_ms: 3000
```

## Try it locally

With rustup's stable toolchain (clippy and rustfmt are installed by default), in any Cargo project:

```bash
cargo fmt --check                                   # diff and exit 1 if anything is unformatted
cargo clippy --all-targets -- -D warnings           # default groups, warnings as errors
cargo clippy --all-targets -- -W clippy::pedantic 2>&1 | grep -oE 'clippy::[a-z_]+' | sort | uniq -c | sort -rn | head
CARGO_BUILD_WARNINGS=deny cargo clippy --all-targets   # same strictness, no rebuild (Cargo 1.97+)
cargo test --doc                                    # doc tests only
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps      # broken intra-doc links and missing docs fail
```

The third line is the survey to run before adopting pedantic: it counts warnings per lint. To see a doc test fail, copy the `parse_duration` starter above into a new library's `src/lib.rs` (`cargo new --lib exercise`), change `ignore` to nothing, and run `cargo test --doc`. Expect:

```text
running 1 test
test src/lib.rs - parse_duration (line 18) ... FAILED

failures:

---- src/lib.rs - parse_duration (line 18) stdout ----
Test executable failed (exit status: 101).

stderr:

thread 'main' (3745212) panicked at /tmp/rustdoctestEiD8DC/doctest_bundle_2024.rs:9:1:
assertion `left == right` failed
  left: Ok(7800s)
 right: Ok(5400s)
```

With `ignore` back, the same command prints `test src/lib.rs - parse_duration (line 18) ... ignored` and `test result: ok`, which is how the bug survived. Finally, put `[lints.clippy] dbg_macro = "deny"` in a manifest, `#[allow(clippy::dbg_macro)]` on a function that calls `dbg!`, and compare `cargo clippy -- -D clippy::dbg_macro` (passes) with `-F clippy::dbg_macro` (error E0453).

## Senior signals

- You keep `rustfmt.toml` to a width and an edition, and you can say why most of its options cost more than they buy.
- You can predict which lint level wins: command-line flags and `[lints]` first, source attributes over them, `forbid` over everything.
- You deny warnings in CI and never in source, and you know what `RUSTFLAGS` costs the build cache and what `CARGO_BUILD_WARNINGS` and `-- -D warnings` cost instead.
- You choose clippy lints individually, with a reason each, and you can name what Tokio, rust-analyzer or Cargo actually enable.
- You treat `expect` with a `reason` as the only acceptable way to silence a lint, and you know when `allow` is still needed.
- You treat doc examples as tests: no `ignore`, `no_run` for side effects, `compile_fail` to document what the API forbids, `cargo doc -D warnings` in CI.
- You float the toolchain where early warning helps and pin it where output must match production, and you have a plan for release day.

## Check yourself

```quiz
- q: |-
    The manifest sets `[lints.clippy] dbg_macro = "deny"` and CI runs `cargo clippy -- -D warnings`. A teammate's function looks like this. What does CI report?

    ```rust
    #[allow(clippy::dbg_macro)]
    pub fn total(prices: &[u64]) -> u64 {
        dbg!(prices.iter().sum())
    }
    ```
  options: ["An error: the manifest's deny outranks attributes in the source", "An error: -D warnings turns the allowed lint back into an error", "Nothing: the source attribute overrides levels set from outside", "A warning: allow lowers deny one step, so dbg_macro still warns"]
  answer: 2
  explanation: >-
    Cargo passes [lints] to the compiler as command-line flags, and -D warnings is a command-line flag too; lint attributes in the source are applied after them and override them. Only forbid (or -F on the command line) cannot be lowered: with -F clippy::dbg_macro the allow becomes error E0453. That is why a no-allow policy has to be enforced by review or by allow_attributes, not by -D warnings.
- q: >-
    A library adds #![deny(warnings)] to lib.rs. Six months later, a new stable Rust adds a warn-by-default lint that fires in the library. Who sees a failed build?
  options: ["Nobody, because new lints never fire on code that compiled before", "The library's own developers, and dependents that use it by path", "Only the library's users who build on the nightly toolchain", "Everyone who depends on the library from crates.io, at their next update"]
  answer: 1
  explanation: >-
    Cargo caps lints for non-path dependencies (--cap-lints), so a registry or Git dependent compiles the crate with its warnings silenced. The crate's own contributors, anyone who vendors it as a path dependency, and anyone building the source directly (a distribution, a bisect with a new compiler) get the new warning as an error. New lints do fire on old code; that is the point of adding them, and it happens on stable, not only nightly.
- q: >-
    A CI workflow sets RUSTFLAGS="-D warnings" for one job but not for another that shares the same target directory cache. What does that cost?
  options: ["Nothing, because RUSTFLAGS affects only how warnings are reported", "Only workspace crates rebuild, since dependencies cap their lints", "Each flag set needs its own build of every crate, dependencies included", "The jobs fail, since Cargo refuses a cache built with other flags"]
  answer: 2
  explanation: >-
    RUSTFLAGS is part of every crate's fingerprint, dependencies included, so a different value means a full rebuild and a second set of artefacts; measured here, switching it recompiled all 73 packages of a small workspace in 5.8 s, against 0.17 s for -- -D warnings or CARGO_BUILD_WARNINGS=deny. Lint capping changes what dependencies report, not whether they rebuild. Cargo keeps both sets side by side rather than refusing.
- q: |-
    A team enables this at the top of `lib.rs` to be thorough. Which statement is true?

    ```rust
    #![warn(clippy::restriction)]
    ```
  options: ["It turns on lints that contradict each other and clippy's defaults", "It has no effect without a matching clippy.toml for each lint", "It adds the lints clippy considers too slow to run by default", "It is the strictest sensible setting, the way ruff's ALL is for Python"]
  answer: 0
  explanation: >-
    Restriction lints each encode some project's house rule, and several contradict each other or the defaults: implicit_return demands the return that needless_return removes. Clippy warns about the group itself (blanket_clippy_restriction_lints), and its README says it should emphatically not be enabled as a whole. The group is about restricting language features, not speed, and clippy.toml configures lints but cannot enable them.
- q: >-
    A crate's CI runs cargo nextest run and cargo clippy --all-targets -- -D warnings. Its README example, copied from a doc comment marked ignore, no longer compiles. Which change catches this next time?
  options: ["Mark the block no_run, so that clippy checks that it compiles", "Add clippy::missing_errors_doc, which checks the examples' code", "Add --all-features to the nextest run so that docs are included", "Remove ignore from the block and add cargo test --doc to CI"]
  answer: 3
  explanation: >-
    Doc tests run only under cargo test (or cargo test --doc); nextest does not run them, and ignore skips the block even there. With ignore removed and cargo test --doc in CI, the example is compiled and run. no_run would compile it, but only if something runs doc tests, and clippy does not. missing_errors_doc checks that an Errors section exists, not that examples work.
```
