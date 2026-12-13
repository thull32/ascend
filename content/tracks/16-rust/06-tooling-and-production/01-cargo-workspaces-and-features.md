---
slug: cargo-workspaces-and-features
title: "Cargo workspaces and features: one lockfile, additive features, and where build time goes"
description: Lay out a Cargo workspace the way maintainers do, predict what feature unification will compile, read a build-timings report, commit and update the lockfile on purpose, declare an MSRV the resolver honours, and audit dependencies with a justified ignore, all measured on a real workspace and this app's own manifests.
minutes: 50
difficulty: medium
tags: [rust, cargo, workspaces, features, build-times, msrv, supply-chain, languages]
---
A Python shop with two services usually has two `requirements.txt` or `pyproject.toml` files, a virtualenv each, and a shared library installed from a Git branch. Python went years without one lockfile story, so teams learned to live with whatever the resolver picked that morning. The first Rust repository such a team builds keeps the same shape:

```toml
# services/orders/Cargo.toml
[package]
name = "orders"
version = "0.1.0"
edition = "2024"

[dependencies]
tokio = { version = "1.38", features = ["full"] }
serde = { version = "1.0.197", features = ["derive"] }
reqwest = "0.12"
shared = { git = "https://github.com/acme/shared", branch = "main" }
```

```toml
# services/billing/Cargo.toml
[package]
name = "billing"
version = "0.1.0"
edition = "2024"

[dependencies]
tokio = { version = "1.40", features = ["full"] }
serde = { version = "1", features = ["derive"] }
reqwest = "0.11"
shared = { git = "https://github.com/acme/shared", branch = "main" }
```

A `Makefile` builds each directory in turn, and `.gitignore` lists `Cargo.lock`. It all builds. A Rust reviewer leaves four comments.

1. **Two packages, two resolutions, two `target/` directories.** Each service resolves its own graph, so `reqwest` 0.11 and 0.12 bring two `hyper`s and two `http`s, every shared crate compiles twice, and the day `shared` takes an `http::StatusCode`, one service cannot pass its own (the production section shows that error).
2. **`features = ["full"]`.** It switches on every part of Tokio. Measured below, it brings twelve more crates and nearly doubles Tokio's cold build.
3. **A Git dependency on a branch, with no lockfile in the repository.** The commit Cargo fetched is recorded only in `Cargo.lock`, so every fresh checkout takes whatever is on `main` that minute.
4. **No `rust-version`, no audit.** Nothing says which compiler the code needs, and nothing tells you when a dependency gets a security advisory.

## The idiom: one workspace, one graph

A **workspace** is a set of packages that Cargo resolves and builds together. In the Cargo Book's "Workspaces" chapter, all packages share one `Cargo.lock` and one output directory at the workspace root. One lockfile means one version of each dependency wherever semver allows; one output directory means a shared crate compiles once. This application's backend is a workspace, and its root manifest is this lesson's worked example:

```toml repo:Cargo.toml
[workspace]
members = ["crates/core", "crates/api", "crates/grader", "crates/builder", "migration"]
# The builder's blessed-dependency template is its own workspace, built for
# wasm32-wasip1 by scripts/builder-toolchains.sh.
exclude = ["crates/builder/toolchain"]
resolver = "3"

[workspace.package]
version = "0.1.0"
edition = "2024"
license = "MIT"
rust-version = "1.97"
repository = "https://github.com/thull32/ascend"
```

The root has no `[package]` section, which makes it a **virtual manifest**. The Cargo Book's "Virtual workspace" section gives two consequences: there is no `package.edition` to infer the resolver from, so `resolver` must be set explicitly, and commands run at the root act on every member unless `default-members` names a subset (`default-members = ["crates/api"]` makes a bare `cargo run` start the server).

`[workspace.package]` and `[workspace.dependencies]` are inheritance tables (stable since Rust 1.64). A member opts in field by field, so a dependency's version and features are written once:

```toml repo:crates/grader/Cargo.toml
[dependencies]
wasmtime = { workspace = true }
wasmtime-wasi = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
```

A member may add features (`tokio = { workspace = true, features = ["process", "io-util"] }` in the builder) but cannot remove any or change the version: one place decides which `tokio` the company runs. Inheritance is opt-in per field, so it is easy to declare something nothing uses. The Cargo Book's "Lints" chapter has two warn-by-default lints for that, `unused_workspace_dependencies` and `unused_workspace_package_fields`. Cargo 1.100.1, building this repository, prints:

```text
warning: unused workspace dependency `hyper`
  --> Cargo.toml:23:1
   |
23 | hyper = "1"
   | ^^^^^
   |
   = note: `cargo::unused_workspace_dependencies` is set to `warn` by default
help: consider removing the workspace dependency `hyper`
warning: unused workspace dependency `pulldown-cmark`
  --> Cargo.toml:71:1
   |
71 | pulldown-cmark = "0.13"
   | ^^^^^^^^^^^^^^
   |
help: consider removing the workspace dependency `pulldown-cmark`
warning: unused field `rust-version` in `workspace.package`
  --> Cargo.toml:12:1
   |
12 | rust-version = "1.97"
   | ^^^^^^^^^^^^
   |
   = note: `cargo::unused_workspace_package_fields` is set to `warn` by default
help: consider removing the field `workspace.package.rust-version`
warning: unused field `repository` in `workspace.package`
  --> Cargo.toml:13:1
   |
13 | repository = "https://github.com/thull32/ascend"
   | ^^^^^^^^^^
   |
help: consider removing the field `workspace.package.repository`
warning: workspace (manifest) generated 4 warnings
```

Cargo 1.98.1 says nothing. The third warning is the interesting one: the workspace declares a minimum Rust version that no member inherits, so it constrains nothing; the lint's documentation says such entries "give the false impression" that they are used.

## When a module should become a crate

A crate is Rust's unit of compilation: rustc runs one crate's front end on one thread, Cargo compiles independent crates in parallel, and incremental compilation works within a crate. So a crate boundary is three things at once.

- **A build-time boundary.** An edit rebuilds the edited crate and the crates that depend on it, and crates that do not depend on each other compile in parallel.
- **A dependency boundary.** A crate's `Cargo.toml` is a list the compiler enforces. This repository's rule that `crates/core` must not depend on HTTP types is a statement about that list (the [tour of the repository](/learn/case-study-ascend/the-system/tour-of-the-repository) traces where the rule bends and how to check it in CI with `cargo tree`); inside one crate, the same rule is a review comment.
- **An API boundary.** Only `pub` items reachable from the crate root are visible to other crates. Inside a crate, every module can reach every `pub(crate)` item.

Split when one of those boundaries carries real weight: a dependency to keep out of part of the code (core and HTTP), code that changes at its own rate (the migration crate), a second consumer (the content validator is an example binary of `ascend-core`, with no web server), or a crate so large its edit loop hurts. Do not split by layer for its own sake: every crate adds a manifest and turns internals into API, and a dozen tiny crates that always change together cost more than they save. The [modules and visibility lesson](/learn/rust/traits-and-api-design/modules-visibility-and-semver) covers the facade; this lesson's exercise prepares one for a split.

### `exclude`, path dependencies, Git dependencies and `[patch]`

`exclude` keeps a directory inside the repository out of the workspace. This repository excludes `crates/builder/toolchain`, the template crate listing what learners' exercises may use, for three reasons its manifest shows: it is built for `wasm32-wasip1`, not the host; it has its own release profile; and as a member its dependencies would be resolved with the server's, so a bump for the server could change what learners compile against. With its own `[workspace]` line and `Cargo.lock`, it resolves alone.

Members depend on each other with `path = "../core"` (publishing also needs a `version`). A Git dependency is fine in an application and a dead end in a library, because crates.io refuses packages that depend on code outside it. For an unreleased fix deep in the graph, `[patch]` in the workspace root replaces a crate everywhere, as long as the replacement satisfies the existing version requirements:

```toml
[patch.crates-io]
# The upstream fix for the pool deadlock is merged but not released.
# Remove this when acme-pool publishes it.
acme-pool = { git = "https://github.com/acme/acme-pool", rev = "<the merge commit>" }
```

Write the removal condition next to it; patches outlive their reasons.

## Features: additive by contract

A **feature** is a named switch that turns on optional code (`#[cfg(feature = "…")]`) and optional dependencies. The Cargo Book's "Feature unification" section states the rule everything follows from: Cargo builds a shared dependency once with the **union** of the features its dependents enable, and "a consequence of this is that features should be *additive*". Enabling a feature must never remove functionality, because any crate in the graph may switch it on without asking you; for mutually exclusive features the book's advice is to avoid them, or at least make the combination a `compile_error!`. This repository's builder crate uses a feature well:

```toml repo:crates/builder/Cargo.toml
[features]
# The HTTP service (`ascend-builder` binary). The library alone pulls in no
# HTTP stack, so `ascend-core` can depend on it.
server = ["dep:axum", "dep:sha2", "dep:anyhow", "dep:tracing-subscriber", "tokio/signal", "tokio/net"]
```

The library compiles learner code; `server` adds an HTTP service around it. Each `dep:` entry turns on an optional dependency (`axum = { workspace = true, optional = true }`); the prefix (Rust 1.60) stops Cargo creating an implicit feature named `axum`, so the dependency stays an implementation detail rather than a public feature name. `tokio/net` enables a feature of an existing dependency, and the binary declares `required-features = ["server"]`. `ascend-core` takes the library alone:

```toml repo:crates/core/Cargo.toml
# Default features only: the compile library, no HTTP types.
ascend-builder = { path = "../builder" }
```

### The classic surprise: one crate's features change another's build

Unification spans everything in one `cargo` invocation, so a crate can compile only because a sibling enabled a feature it forgot to ask for. In this two-crate workspace, `model` derives `Serialize` but depends on plain `serde = "1"`; `api` depends on `model` and on `serde` with `derive`.

```rust
#[derive(Debug, serde::Serialize)]
pub struct Order {
    pub id: u64,
    pub total_cents: u64,
}
```

`cargo build` at the root succeeds and `cargo run -p api` prints `{"id":7,"total_cents":1250}`. Build `model` alone, as `cargo test -p model` and `cargo publish` do (registry path shortened):

```text
error[E0433]: cannot find `Serialize` in `serde`
   --> crates/model/src/lib.rs:1:24
    |
  1 | #[derive(Debug, serde::Serialize)]
    |                        ^^^^^^^^^ could not find `Serialize` in `serde`
    |
note: found an item that was configured out
   --> ~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/serde-1.0.230/src/lib.rs:273:37
    |
271 | #[cfg(feature = "serde_derive")]
    |       ------------------------ the item is gated behind the `serde_derive` feature
272 | #[cfg_attr(docsrs, doc(cfg(feature = "derive")))]
273 | pub use serde_derive::{Deserialize, Serialize};
    |                                     ^^^^^^^^^
```

`cargo tree -e features -i serde` answers "who turned this on?" (paths shortened):

```text
serde v1.0.230
├── serde feature "default"
│   ├── api v0.1.0 (…/unify/crates/api)
│   │   └── api feature "default" (command-line)
│   └── model v0.1.0 (…/unify/crates/model)
│       └── model feature "default" (command-line)
│           └── api v0.1.0 (…/unify/crates/api) (*)
├── serde feature "derive"
│   └── api v0.1.0 (…/unify/crates/api) (*)
├── serde feature "serde_derive"
│   └── serde feature "derive" (*)
└── serde feature "std"
    └── serde feature "default" (*)
```

`derive` arrives only through `api`; the fix is one word in `model`'s manifest, and the habit that finds such bugs is building each publishable crate on its own (`cargo hack`, below). The same mechanism is why this repository's CI checks the builder's `server` feature in its own invocation:

```yaml repo:.github/workflows/ci.yml
      # The builder's HTTP service (src/service.rs, the binary, tests/service.rs)
      # is behind its `server` feature. Linted and tested in their own
      # invocations, so the workspace builds above keep the feature sets the
      # other crates really use.
      - name: Clippy (builder service)
        run: cargo clippy -p ascend-builder --all-targets --features server
```

Turn `server` on in the workspace build and `ascend-core` would compile against a builder with axum inside. Nothing would fail, which is the problem: "core has no HTTP stack" would stop being tested.

### What the resolver versions changed

`resolver = "2"` (the default from edition 2021) stops unifying in three places, per the Cargo Book's "Feature resolver version 2": target-specific dependencies for a target not being built; build dependencies and proc macros against the same crate used normally; and dev-dependencies, unless tests or examples are being built. Before it, a dev-dependency on Tokio with `full` compiled all of Tokio into release builds too. The price is that one crate can compile twice: `cargo tree -d` on this repository lists `bitflags v2.13.2` twice, once for the host (build scripts, proc macros) and once for the target. `resolver = "3"` (the default from edition 2024, Rust 1.84 or later) changes nothing about features; it makes version selection MSRV-aware, below.

### `default-features = false`, and seeing what you build

Default features are the author's guess at what most users want. For a dependency you use narrowly, turn them off and list what you need, with a comment saying why:

```toml repo:Cargo.toml
# --- code grading ---
# Only what the grader needs: the Cranelift compiler and the runtime. No
# component model, GC or threads, which learner programs never use.
wasmtime = { version = "51.0.1", default-features = false, features = ["cranelift", "runtime", "std", "parallel-compilation", "winch"] }
wasmtime-wasi = { version = "51.0.1", default-features = false, features = ["p1"] }
```

Resolved in an empty crate with `cargo tree`, `wasmtime` 51.0.1 with its defaults brings 144 packages; with this line, 89. The same comparison for Tokio, built cold with `-j4`: `features = ["full"]` compiled 21 crates in 4.7 to 4.8 s; `["rt", "macros"]` compiled 9 in 2.7 to 2.8 s. The saving lasts only until one `wasmtime = "51"` elsewhere in the graph unifies the defaults back in; `cargo tree -e features -i wasmtime` shows whether it happened. `cargo tree -d` lists crates present in more than one version: 21 names in this workspace's 534-package lockfile, from `base64` 0.22 and 0.23 to `tower-http`, used at 0.7 by the server while `reqwest` pulls 0.6 (`cargo tree -i tower-http@0.6` shows that). Each duplicate costs compile time and binary size, and its types cannot cross between the two halves.

Features also multiply what you must test: the Cargo Book's "Feature combinations" section notes that tests, docs and clippy run with default features only. `cargo hack`, a third-party subcommand, runs a command per package and per feature (`--each-feature`) or per combination (`--feature-powerset`, bounded by `--depth`). A library with features runs `cargo hack check --each-feature --no-dev-deps` in CI.

## Where build time goes

Measure build time before arguing about it. `cargo build --timings` writes an HTML report: a bar per compilation unit on a timeline, concurrency over time, and each unit's time split into front end and code generation. Here is a small workspace on this machine (Rust 1.98.1, a 32-thread Ryzen 9 9950X3D under WSL2, always `-j4` because the machine is shared): a library `orders` (serde, serde_json) and an axum server with tokio and tracing, 73 packages. A cold `cargo build --timings` took 10.1 s of wall time for 30.2 s of compilation:

| Unit | Started | Finished | Why it matters |
|---|---|---|---|
| `proc-macro2`, `quote` | 0.50 s | 1.08 s | Everything below waits for them |
| `syn` | 1.08 s | 4.89 s | The longest single unit (2.6 s front end, 1.2 s codegen) |
| `serde_derive`, `tokio-macros` | 4.89 s | 6.40 s | Proc macros: cannot start until `syn` is built |
| `serde` | 6.40 s | 6.62 s | Re-exports the derive, so it waits too |
| `tokio` | 5.30 s | 7.14 s | Waited for `tokio-macros` |
| `axum` | 7.18 s | 9.11 s | Waited for `tokio` and `serde` |
| `server` (the binary) | 9.11 s | 10.09 s | Its own code plus linking |

That is the shape of most Rust builds. The **proc-macro chain** (`proc-macro2`, `quote`, `syn`, then each derive) holds the critical path for the first two-thirds of the build. **Generic code** compiles where it is used: `serde_json::from_str::<Vec<Order>>` and the derived `Deserialize` are monomorphised in *your* crate, so a crate full of derives builds slowly from short source. **Codegen units** split a crate's code generation across threads (the Cargo Book's "Profiles" chapter gives the defaults: 256 for incremental builds, 16 for non-incremental ones such as release); fewer units optimise better and build slower. **Linking** happens per binary and test target; since Rust 1.90 the default linker on `x86_64-unknown-linux-gnu` is LLD, which the release announcement says links large and debug-heavy binaries faster than BFD. The edit loop matters more than the cold build (same workspace, five runs for cold builds, two for the rest):

| Build | Time |
|---|---|
| Cold `cargo build` | 7.3 to 10.1 s |
| No change | 0.04 to 0.14 s |
| Add a function to `orders`, `cargo build` | 0.56 to 0.59 s |
| Edit the server binary, `cargo build` | 0.59 to 0.99 s |
| First `cargo check` after those builds | 4.1 to 4.4 s |
| Add a function to `orders`, `cargo check` | 0.13 to 0.21 s |

`cargo check` stops before code generation and linking: about three times faster on an edit here, more on a large crate. Its metadata-only artefacts are not shared with `build`, so the first `check` after a build is cold. What helps, roughly in order of return:

1. **Fewer and lighter dependencies**: `default-features = false` and `cargo tree -d` above.
2. **Crates split along change boundaries.**
3. **`cargo check` in the loop** (rust-analyzer runs it for you).
4. **Caching in CI**: `Swatinem/rust-cache` here; `sccache` for individual rustc invocations; `cargo-chef` for Docker layers (the [build and deploy case study](/learn/case-study-ascend/shipping/build-and-deploy) traces which change rebuilds which layer).
5. **A faster linker** where LLD is not already the default: `mold` or `lld` in `.cargo/config.toml`.
6. **Profile settings.** This repository's dev profile has one:

```toml repo:Cargo.toml
[profile.dev]
opt-level = 0
[profile.dev.package."*"]
opt-level = 2
```

`"*"` means every package that is not a workspace member. Dependencies compile once and stay cached, so optimising them costs only cold builds, while your own crates stay at `opt-level = 0` for fast edits. Measured on the small workspace with an example that parses 3.8 MB of orders JSON and sums it (best of five):

| Profile | Cold dev build | Parse and sum |
|---|---|---|
| `dev`, as generated | 8.7 to 11.1 s | 75 to 83 ms |
| `dev` with dependencies at `opt-level = 2` | 21.5 to 22.4 s | 26 to 29 ms |
| The same, plus `orders` itself at `opt-level = 2` | not measured | 4.3 to 4.5 ms |
| `release` | not compared | 3.7 ms |

The override doubled the cold build and made the debug binary three times faster: a good trade for a workspace like this one, whose tests spend their time in dependency code (a WebAssembly engine, password hashing). It did not get near release speed, because the serde code that parses `Order` is generic, instantiated inside `orders`, and compiled at `orders`' optimisation level. Dependencies' generic code runs at *your* crate's level, which the Cargo Book's "Overrides and generics" section warns about (its example is nalgebra).

## The lockfile, and updating on purpose

`Cargo.lock` records the exact version and checksum of every package. The Cargo FAQ's "Why have `Cargo.lock` in version control?" lists what that buys: `git bisect` that rebuilds the past exactly, CI that fails only because of new commits. For years the advice was to commit it for binaries but not libraries; in August 2023 the Cargo team changed it: Ed Page's post ["Change in Guidance on Committing Lockfiles"](https://blog.rust-lang.org/2023/08/29/committing-lockfiles/) asks people to do what is best for their project, suggests committing the lockfile as the starting point, and made `cargo new` stop ignoring it for libraries. The FAQ's caveat for library authors: the lockfile does not affect your consumers, who resolve your `Cargo.toml` requirements in their own graph. Three practices go with a committed lockfile:

- **`--locked` where reproducibility matters.** `cargo build --locked` fails instead of rewriting a stale lockfile; use it for release builds. `cargo install` ignores a crate's lockfile unless you pass `--locked`, which is why a tool that installed yesterday can fail today.
- **Updates are changes.** `cargo update` (or `-p tokio` for one crate) goes in its own commit, so a regression bisects to it. This repository's `.github/dependabot.yml` proposes grouped weekly updates and merges non-major ones once CI passes; Renovate is the common alternative.
- **Test the newest versions too.** The Cargo Book's "Verifying Latest Dependencies" suggests a non-blocking CI job that runs `cargo update`, then the tests: what a library's users will get.

## MSRV: the oldest compiler you promise

`rust-version` in `[package]` is your **minimum supported Rust version**. Per the Cargo Book's "The `rust-version` Field", an older toolchain gets a clear error instead of a compile failure deep in your code:

```text
error: rustc 1.98.1 is not supported by the following package:
  orders@0.1.0 requires rustc 1.99
```

Since Rust 1.84 the resolver reads it too: the 1.84 announcement introduced the MSRV-aware resolver as an opt-in (`incompatible-rust-versions = "fallback"`), and resolver 3 made it the default. With `rust-version = "1.80"` in the small workspace, generating the lockfile on Rust 1.98.1 printed:

```text
     Locking 60 packages to latest Rust 1.80 compatible versions
      Adding hyper-util v0.1.20 (available: v0.1.22, requires Rust 1.85)
      Adding matchit v0.8.4 (available: v0.8.6)
      Adding tokio v1.53.4 (available: v1.54.2, requires Rust 1.85)
```

It preferred the newest versions whose own `rust-version` is at most 1.80 and said what it held back (`matchit` for another reason: axum requires exactly 0.8.4). The resolver chapter's "Rust version" section gives the limit: if no compatible version satisfies a requirement, it picks one anyway rather than failing.

Choosing an MSRV is a policy. The Cargo Book's "Setting and Updating Rust Version" lists options: latest stable is simplest; "N-2" (a two-release grace window) is common; crates deep in the ecosystem go older because their users' users run distribution compilers. A promised MSRV must be tested; the book's "Verifying `rust-version`" job runs `cargo hack check --rust-version --workspace --all-targets --ignore-private`.

An application asks a different question: which compiler does the team build with? A `rust-toolchain.toml` (`channel = "1.98.1"`, plus components and targets) pins it, and rustup installs it on first use: every machine agrees and upgrades become deliberate commits. Tracking stable brings new lints and faster compilers early, and CI that changes under you every six weeks. This repository does both, for different things:

```yaml repo:.github/workflows/ci.yml
      # Two Rusts. Stable, the default, for the repository's own fmt, clippy
      # and tests (and the grader's test fixtures, compiled for wasm32-wasip1
      # at test time). And the pinned one learners' code is compiled with in
      # production (crates/builder/toolchain/rust-version, what the builder
      # image installs): the builder's workspace, reference solutions, lesson
      # code blocks and starters are checked with it, so CI and production
      # agree when clippy changes a lint.
```

The server's code floats, because early warning is valuable and nothing outside depends on its compiler. The compiler that judges learners is pinned, because a lint added in a new clippy would otherwise fail exercises in CI that production accepts. Pin what must match production; float what you want early warning on (the [next lesson](/learn/rust/tooling-and-production/clippy-rustfmt-and-ci) tells of the day floating broke this CI). And the `rust-version` cargo 1.100 flagged constrains nothing until members write `rust-version.workspace = true`: until then no resolver honours it and no compiler is refused.

## Dependency hygiene

Every dependency is code you ship and did not review. The RustSec Advisory Database ("a vulnerability database for the Rust ecosystem") records advisories against crates.io crates, including crates declared unmaintained, and exports them to OSV and the GitHub Advisory Database. `cargo audit` checks a `Cargo.lock` against it; this repository's CI audits three lockfiles and documents one exception:

```toml repo:.cargo/audit.toml
# cargo audit configuration (CI runs `cargo audit`).
[advisories]
ignore = [
    # libsqlite3-sys 0.37 (bundled SQLite CVE). It is in Cargo.lock only as an
    # optional dependency of sqlx-sqlite, which nothing enables: Ascend uses
    # Postgres, and `cargo tree --workspace --target all | grep sqlite` is
    # empty, so no SQLite is compiled. Drop this once sqlx moves to >= 0.39.
    "RUSTSEC-2026-0459",
]
```

That is the model of a justified ignore: what the advisory is, why it does not apply, the command that proves it (it still prints nothing), and when to remove it. Without the file, `cargo audit` 0.22.2 reports:

```text
Crate:     libsqlite3-sys
Version:   0.37.0
Title:     `libsqlite3-sys` via C SQLite CVE-2026-119375
Date:      2026-10-30
ID:        RUSTSEC-2026-0459
URL:       https://rustsec.org/advisories/RUSTSEC-2026-0459
Severity:  6.8 (medium)
Solution:  Upgrade to >=0.39.0
```

then two "unmaintained" warnings and `error: 1 vulnerability found!`. A lockfile lists optional dependencies no feature enables, so a scanner can flag code you never compile; checking `cargo tree` first is the difference between a justified ignore and a silenced alarm.

`cargo deny` has four checks configured in `deny.toml`: **advisories** (the same database, plus yanked crates), **bans** (forbidden crates and duplicate versions), **licenses** (an allow-list) and **sources** (only crates.io and named Git hosts). `cargo vet`, from Mozilla, answers what an advisory database cannot: has anyone you trust read this code? It records audits per crate version against criteria such as `safe-to-deploy`, imports other organisations' audits, and tracks unaudited crates as exemptions to shrink.

Before adding a crate, look at maintenance (recent releases, answered issues, more than one maintainer), adoption (reverse dependencies on crates.io), what it brings (`cargo tree` on a scratch crate; build scripts and proc macros run code on your machine), its `unsafe` (the [unsafe and FFI lesson](/learn/rust/tooling-and-production/unsafe-and-ffi) covers reading it), and whether twenty lines of your own would do. Every crate also adds to every cold build.

## What the community settled on, and where it still argues

Settled: workspaces for multi-crate repositories (Tokio's and rust-analyzer's roots are virtual manifests; ripgrep and Cargo keep their main package at the root), resolver 2 or later, additive features, `cargo audit` or `cargo deny` in CI, and a committed lockfile for applications.

Still argued:

**Lockfiles in libraries.** The 2023 guidance leaves it to the project. The case for committing: reproducible CI and bisects. The case against: CI then tests the versions in your lockfile, not the ones your users will get, unless you also run the latest-dependencies job.

**How old an MSRV.** Foundational crates hold an old MSRV for years; others track latest stable and say so, relying on the MSRV-aware resolver to give users who declare an older `rust-version` compatible releases.

**Many small crates or a few large ones.** Some split aggressively for build parallelism; others note that each boundary turns internals into API. Very large workspaces sometimes add a generated "workspace-hack" crate (`cargo hakari`) that enables the union of features on shared dependencies, so building one member resolves the same features as building all.

This course's position: one workspace per repository with inherited dependencies; split crates for a dependency rule or a second consumer before splitting for build time, and measure build time with `--timings` before and after; commit the lockfile everywhere and add a scheduled latest-dependencies job to libraries; `rust-version` declared and tested for anything published, a pinned `rust-toolchain.toml` for anything whose compiler must match production; `cargo deny` (or `cargo audit`) in CI, every ignore with a reason and a removal condition.

## When to break the rule

- **Separate workspaces in one repository** when the parts must resolve independently: a different target (this repository's excluded toolchain template), a different MSRV policy, or a crate whose lockfile is itself an artefact.
- **A non-additive feature** at the edge of the graph, in a binary nobody depends on (`--features jemalloc` or a backend choice), where no other crate can turn it on. In a library, use runtime configuration or separate crates.
- **A Git dependency** in an application, pinned with `rev` and a comment, while waiting for a release. Never in a library you publish.
- **Ignoring an advisory**, with the proof it does not apply and the condition for removing the ignore, as above.
- **Not committing the lockfile** for a library whose CI deliberately tests the newest versions on every run, and says so.

## How it fails in production

**Symptom: `cargo publish` of a library, or a downstream user's build, fails with `cannot find derive macro` or a missing function, while your workspace builds cleanly.** Diagnosis: feature unification hid a missing feature (the `model` and `serde` example). `cargo tree -e features -i serde -p model` shows the feature arriving only through a sibling. Fix: declare the feature in the crate that uses it; in CI, build each publishable package alone (`cargo hack check --each-feature`), not only the workspace.

**Symptom: after a routine dependency update, a call between two of your crates fails to compile with `expected http::StatusCode, found a different http::StatusCode`.** Two major versions of one crate are in the graph, and their types are unrelated. Here a function taking `http` 1's `StatusCode` was called with one from `http` 0.2:

```text
error[E0308]: mismatched types
 --> src/main.rs:8:33
  |
8 |     println!("{}", is_retryable(status));
  |                    ------------ ^^^^^^ expected `http::StatusCode`, found a different `http::StatusCode`
  |                    |
  |                    arguments to this function are incorrect
  |
note: there are multiple different versions of crate `http` in the dependency graph
```

(The note goes on to point at the two definitions, in `http-1.6.0` and `http-0.2.12`.) Diagnosis: `cargo tree -d` and `cargo tree -i http@0.2`. Fix: move the lagging dependency to the same major version, or convert at the edge (`StatusCode::from_u16(old.as_u16())`); keep types from a fast-moving crate out of your own public APIs.

**Symptom: CI goes red overnight on a branch nobody touched, in the audit step.** A new RustSec advisory names a crate in your lockfile. Diagnosis: read the advisory and run `cargo tree -i <crate> --workspace --target all` to see whether you compile the affected code. Fix: update (`cargo update -p <crate> --precise <fixed>`), or, if it does not apply, an ignore with the evidence and an expiry, as in `.cargo/audit.toml`. Never delete the audit step to get green.

**Symptom: a Docker image that built last week fails to build from the same commit.** Diagnosis: the build did not use the lockfile (it was not committed, or `cargo install` without `--locked` pulled a new transitive version that requires a newer compiler or broke semver). Fix: commit `Cargo.lock`, build with `--locked`, and pin the toolchain the image builds with.

## What a reviewer flags

- **A version written in a member's `Cargo.toml` that the workspace already declares.** Inherit it with `workspace = true`.
- **`features = ["full"]` or untouched defaults on a heavy dependency.** List the features used; measure with `cargo tree`.
- **A feature that removes or changes behaviour.** Features are additive; use configuration or a separate crate.
- **An optional dependency without `dep:`.** It silently becomes a public feature name you must keep forever.
- **A new dependency without a reason.** Ask what it brings (`cargo tree`), who maintains it, and whether the standard library or an existing dependency covers it.
- **`Cargo.lock` in `.gitignore`, or a release build without `--locked`.**
- **An audit ignore with no reason or expiry.**
- **`[patch]` or a Git dependency without a comment saying when it goes away.**

## Exercises

Cargo itself does not run in the exercise sandbox: one crate is compiled, so workspaces, features and the resolver cannot be exercised there. What survives is the judgement behind a crate split: what the new crate's API is, and what stays inside it.

```exercise
id: draw-the-crate-boundary
title: "Fix it: give the pricing module the API its crate will have"
prompt: |
  The checkout service's pricing code is moving into its own workspace crate, `pricing`, so the
  invoicing service can use it too. The test file plays the invoicing service: it imports the new
  crate's API from the crate root, and it does not compile yet.

  The crate's public API is exactly `Cents`, `Line`, `Quote`, `QuoteError` and `quote`, exported
  from the root by name. Everything else (`Discount`, `percent_of`, `parse_code`, `amount_off`,
  `subtotal`) is an implementation detail the invoicing service must not be able to name, because
  once another crate uses it, changing it is a breaking change. So the three modules stay, but
  become private, and the root re-exports the API.

  Done when the tests pass and the compiler is quiet with `unreachable_pub` added: an item marked
  `pub` that no other crate can reach should say what it really is (`pub(crate)`, or private).
  No `pub mod`, no glob re-export, and no re-export of the internals.
languages: [rust]
starter:
  rust: |
    //! Pricing for the checkout service. It is moving into its own workspace crate,
    //! `pricing`, so that the checkout and invoicing services can share it.

    pub mod money {
        /// An amount of money in cents.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub struct Cents(pub u64);

        pub fn percent_of(amount: Cents, percent: u64) -> Cents {
            Cents(amount.0 * percent / 100)
        }
    }

    pub mod discounts {
        use crate::money::{Cents, percent_of};

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Discount {
            Percent(u64),
            Fixed(Cents),
        }

        pub fn parse_code(code: &str) -> Option<Discount> {
            match code {
                "SAVE10" => Some(Discount::Percent(10)),
                "FIVEOFF" => Some(Discount::Fixed(Cents(500))),
                _ => None,
            }
        }

        /// How much `discount` takes off `subtotal`, never more than the subtotal.
        pub fn amount_off(subtotal: Cents, discount: Discount) -> Cents {
            let off = match discount {
                Discount::Percent(p) => percent_of(subtotal, p),
                Discount::Fixed(c) => c,
            };
            Cents(off.0.min(subtotal.0))
        }
    }

    pub mod quoting {
        use crate::discounts::{amount_off, parse_code};
        use crate::money::Cents;

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct Line {
            pub unit_price: Cents,
            pub quantity: u32,
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct Quote {
            pub subtotal: Cents,
            pub discount: Cents,
            pub total: Cents,
        }

        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum QuoteError {
            EmptyBasket,
            UnknownCode(String),
        }

        pub fn subtotal(lines: &[Line]) -> Cents {
            Cents(
                lines
                    .iter()
                    .map(|l| l.unit_price.0 * u64::from(l.quantity))
                    .sum(),
            )
        }

        pub fn quote(lines: &[Line], code: Option<&str>) -> Result<Quote, QuoteError> {
            if lines.is_empty() {
                return Err(QuoteError::EmptyBasket);
            }
            let subtotal = subtotal(lines);
            let discount = match code {
                None => Cents(0),
                Some(code) => {
                    let d =
                        parse_code(code).ok_or_else(|| QuoteError::UnknownCode(code.to_string()))?;
                    amount_off(subtotal, d)
                }
            };
            Ok(Quote {
                subtotal,
                discount,
                total: Cents(subtotal.0 - discount.0),
            })
        }
    }
test_file:
  rust: |
    // This file is the other crate in the workspace: it sees only what the
    // pricing crate exports from its root.
    use exercise::{Cents, Line, Quote, QuoteError, quote};

    fn basket() -> Vec<Line> {
        vec![
            Line {
                unit_price: Cents(1_200),
                quantity: 2,
            },
            Line {
                unit_price: Cents(350),
                quantity: 1,
            },
        ]
    }

    #[test]
    fn a_quote_without_a_code_charges_the_subtotal() {
        let got = quote(&basket(), None);
        let want = Quote {
            subtotal: Cents(2_750),
            discount: Cents(0),
            total: Cents(2_750),
        };
        assert_eq!(got, Ok(want));
    }

    #[test]
    fn a_percent_code_takes_its_share_off() {
        let got = quote(&basket(), Some("SAVE10")).map(|q| (q.discount, q.total));
        assert_eq!(got, Ok((Cents(275), Cents(2_475))));
    }

    #[test]
    fn a_fixed_code_never_takes_more_than_the_subtotal() {
        let cheap = [Line {
            unit_price: Cents(300),
            quantity: 1,
        }];
        let got = quote(&cheap, Some("FIVEOFF")).map(|q| q.total);
        assert_eq!(got, Ok(Cents(0)));
    }

    #[test]
    fn an_unknown_code_is_an_error_that_names_it() {
        let got = quote(&basket(), Some("FREE"));
        assert_eq!(got, Err(QuoteError::UnknownCode("FREE".to_string())));
    }

    #[test]
    fn an_empty_basket_is_an_error() {
        assert_eq!(quote(&[], None), Err(QuoteError::EmptyBasket));
    }
lints: [unreachable_pub]
forbid:
  - pattern: '\bpub\s+mod\b'
    message: "Keep the modules private: the crate root is the API, and a public module publishes everything `pub` inside it."
  - pattern: '\bpub\s+use\s+[^;]*\*'
    message: "Re-export the API by name. A glob re-export publishes every internal helper too."
  - pattern: '\bpub\s+use\s+[^;]*\b(?:percent_of|parse_code|amount_off|subtotal|Discount)\b'
    message: "Only `Cents`, `Line`, `Quote`, `QuoteError` and `quote` are the new crate's API."
hints:
  - "`pub use money::Cents;` at the top of the file makes `exercise::Cents` exist. The same works for the items in `quoting`; a module and a function may share the name `quote`, because they live in different namespaces."
  - "Once `mod money` is private, `pub fn percent_of` is reachable by nobody outside the crate, and `unreachable_pub` says so. `discounts` still calls it, so it needs `pub(crate)`."
  - "`subtotal` is only called inside `quoting`: it can be private. `Cents` keeps its `pub` field, because the test builds `Cents(1_200)`."
time_limit_ms: 3000
```

## Try it locally

You need a Rust toolchain from rustup and a network connection for crates.io. Make the two-crate workspace from the feature-unification section:

```bash
mkdir unify && cd unify
cat > Cargo.toml <<'EOF'
[workspace]
members = ["crates/*"]
resolver = "3"

[workspace.package]
edition = "2024"
version = "0.1.0"

[workspace.dependencies]
serde = "1"
serde_json = "1"
EOF
cargo new --lib crates/model && cargo new crates/api
cargo add -p model serde
cargo add -p api serde --features derive && cargo add -p api serde_json
cargo add -p api model --path crates/model
```

(Inside the workspace, `cargo new` writes `edition.workspace = true` and `version.workspace = true`, and `cargo add` writes `serde.workspace = true` because the workspace declares `serde`.) Put the `Order` struct from the lesson in `crates/model/src/lib.rs`, and in `crates/api/src/main.rs` print `serde_json::to_string(&model::Order { id: 7, total_cents: 1250 }).unwrap()`. Then:

```bash
cargo run -p api                  # {"id":7,"total_cents":1250}
cargo build -p model              # error[E0433]: cannot find `Serialize` in `serde`
cargo tree -e features -i serde   # "derive" is enabled only by api
cargo build --timings             # opens target/cargo-timings/cargo-timing.html
```

In the timings report, find `syn` and the derive crates and see how much of the timeline waits for them. In any real project, `cargo tree -d` lists duplicate versions, and `cargo install cargo-audit --locked && cargo audit` prints each advisory's crate, ID, title and solution, ending in `error: N vulnerabilities found!` if any apply. Finally, add `rust-version = "1.80"` to `[workspace.package]` and `rust-version.workspace = true` to both members, delete `Cargo.lock` and run `cargo generate-lockfile`: `Locking … to latest Rust 1.80 compatible versions` and any `(available: …, requires Rust …)` lines are the MSRV-aware resolver at work.

## Senior signals

- You explain feature unification as "one build of each crate per invocation, with the union of features", and you can show with `cargo tree -e features -i` which package turned a feature on.
- You treat features as additive by contract, put optional dependencies behind `dep:`, and turn off default features on heavy dependencies with a comment saying what is used.
- You split a crate for a dependency rule, a second consumer or a measured build-time win, and you know each split turns internals into API.
- You read a `--timings` report for the critical path (the proc-macro chain, a slow leaf like `syn`, the final link) before proposing a fix, and you know generic dependency code compiles at your crate's optimisation level.
- You commit the lockfile, build releases with `--locked`, update dependencies in their own commits, and test the newest versions on a schedule.
- You declare `rust-version` where something is published and test it, and you can say what the MSRV-aware resolver does with it and why a pinned toolchain and floating stable answer different questions.
- An audit ignore you write carries its evidence and its expiry.

## Check yourself

```quiz
- q: |-
    A workspace has two members. `model` depends on `serde = "1"` and uses `#[derive(serde::Serialize)]`; `api` depends on `model` and on `serde = { version = "1", features = ["derive"] }`. What happens?

    ```text
    $ cargo build            # at the workspace root
    $ cargo build -p model
    ```
  options: ["Both commands succeed, because the lockfile records serde's features", "The first fails with a feature conflict and the second succeeds", "The first succeeds and the second fails to find `Serialize`", "Both commands fail, because model never asks for the derive feature"]
  answer: 2
  explanation: >-
    Cargo builds serde once per invocation with the union of the features the selected packages enable. At the root both members are selected, so api's derive feature reaches model. With -p model only model's own requirements count, and serde is built without derive, so rustc reports E0433 with a note that the item was configured out. The lockfile records versions and checksums, not features, and unifying features never causes a conflict by itself.
- q: |-
    A service crate's manifest has this line. What would a reviewer ask first?

    ```toml
    [dependencies]
    tokio = { version = "1", features = ["full"] }
    ```
  options: ["To pin the exact patch version, so that every build gets the same Tokio", "To add `default-features = false`, since Tokio's defaults include `full`", "To list the features the service uses, since `full` compiles all of Tokio", "To move Tokio into dev-dependencies, since only the tests use the runtime"]
  answer: 2
  explanation: >-
    full switches on the file system, process, signal and multi-threaded runtime modules and their dependencies; measured here, Tokio with full compiled 21 crates in about 4.7 s against 9 crates in about 2.7 s with rt and macros. The lockfile already fixes the exact version for reproducibility, so an exact requirement only makes updates harder. A service uses the runtime in production, not only in tests. Tokio's default feature set is empty, so default-features = false changes nothing.
- q: >-
    A workspace sets `[profile.dev.package."*"] opt-level = 2`. A debug build of a member crate that calls `serde_json::from_str::<Vec<Order>>` on derived types is three times faster than before, but still about seven times slower than release. Why?
  options: ["Debug builds keep overflow checks in serde, which dominate parsing time", "Generic serde code is instantiated in the member crate, still at opt-level 0", "The override applies only to dependencies that have no build script", "The dev profile ignores opt-level for crates fetched from the registry"]
  answer: 1
  explanation: >-
    "*" applies to every non-member package, and those were optimised. But from_str::<Vec<Order>> and the derived Deserialize impl are monomorphised in the crate that names Order, so that code is compiled at the member's opt-level 0. Measured here, raising the member to opt-level 2 as well took the parse from 26-29 ms to 4.3-4.5 ms, near release's 3.7 ms. Build scripts and registry origin have nothing to do with it, and overflow checks are a small cost next to unoptimised code.
- q: >-
    A library on crates.io commits its Cargo.lock and its CI is green. A user adds the library to their application and the build fails in one of the library's dependencies. How can both be true?
  options: ["crates.io strips the lockfile, so users build with the oldest versions", "The user's toolchain ignores lockfiles unless they also pass --locked", "Users resolve the library's Cargo.toml requirements, not its lockfile", "Cargo merges the two lockfiles and picks the higher version of each crate"]
  answer: 2
  explanation: >-
    A dependency's lockfile does not affect its consumers: the application resolves every requirement in its own graph and its own Cargo.lock, so it can get newer versions than the library's CI tested. That is why the Cargo Book suggests a job that runs cargo update and tests the latest versions. Nothing selects the oldest versions, there is no merging of lockfiles, and --locked only refuses to change the application's own lockfile.
- q: >-
    A crate sets `rust-version = "1.80"` and uses resolver 3. The newest Tokio requires Rust 1.85. What does `cargo update` do on a Rust 1.98 toolchain?
  options: ["It picks the newest Tokio whose rust-version is 1.80 or older", "It fails, asking you to raise rust-version or pin Tokio by hand", "It picks the newest Tokio and marks the crate as needing Rust 1.85", "It picks the newest Tokio, since the toolchain in use is 1.98"]
  answer: 0
  explanation: >-
    Resolver 3 defaults incompatible-rust-versions to fallback, so the resolver prefers versions whose own rust-version is compatible with yours and prints what it held back, as in "Adding tokio v1.53.4 (available: v1.54.2, requires Rust 1.85)". The toolchain you run does not decide it; your declared MSRV does. It never fails for this reason: if no compatible version satisfies a requirement it picks one anyway. Cargo never rewrites your rust-version.
- q: >-
    CI's cargo audit step fails on an advisory for a crate that appears in Cargo.lock only as an optional dependency of another crate. Which response would a senior reviewer accept?
  options: ["Pin the vulnerable crate to its current version so it cannot change", "Delete the audit step until upstream releases a fixed version", "Ignore it with a comment giving the cargo tree proof and a removal condition", "Ignore the advisory with no comment, since optional crates never compile"]
  answer: 2
  explanation: >-
    A lockfile can list optional dependencies that no feature enables, so the advisory may not apply, but that has to be shown: cargo tree --workspace --target all printing nothing for the crate is the evidence, and the ignore should say when to drop it, as this repository's .cargo/audit.toml does. An uncommented ignore outlives its reason and can hide the day a feature does enable the crate. Deleting the step removes every future alarm, and pinning keeps the vulnerable version.
```
