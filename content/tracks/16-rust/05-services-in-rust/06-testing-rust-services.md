---
slug: testing-rust-services
title: "Testing Rust services: test layout, handlers without a socket, fakes over mocks, properties and snapshots"
description: Lay out unit, integration and doc tests the way Cargo builds them, test axum handlers in-process with oneshot, replace monkeypatching with traits at the seams and fakes that keep real behaviour, find edge cases with proptest and pin responses with insta, and keep the suite fast and deterministic, measured and read against this app's own API tests.
minutes: 55
difficulty: medium
tags: [rust, testing, axum, proptest, insta, mocks, fakes, languages]
---
In pytest, a dependency is never in the way. `monkeypatch` swaps a module attribute, `mock.patch` replaces a function for the length of a `with` block, and a test can assert that the replacement was called:

```python
@patch("orders.service.inventory")
def test_place_order(inventory):
    inventory.available.return_value = 5
    place_order([("A-1", 2)])
    inventory.available.assert_called_once_with("A-1")
    inventory.reserve.assert_called_once_with("A-1", 2)
```

Rust has no attribute to patch: a function call is resolved at compile time. So the first month of Rust testing reaches for the nearest equivalent, a trait with `mockall`'s `#[automock]` on it, and writes the same test:

```rust
#[cfg_attr(test, mockall::automock)]
pub trait Inventory {
    fn available(&self, sku: &str) -> Result<u32, InventoryError>;
    fn reserve(&mut self, sku: &str, quantity: u32) -> Result<(), InventoryError>;
}
```

```rust
/// Written against version 1, which asked `available` first.
#[test]
fn with_a_mock() {
    let mut inv = MockInventory::new();
    inv.expect_available()
        .with(eq("A-1"))
        .times(1)
        .returning(|_| Ok(5));
    inv.expect_reserve()
        .with(eq("A-1"), eq(2))
        .times(1)
        .returning(|_, _| Ok(()));
    assert_eq!(place_order(&mut inv, &[("A-1", 2)]), Ok(()));
}
```

It passed. Then someone removed the `available` check from `place_order`, because `reserve` already refuses what is not in stock and the separate check was a race in production (two requests both see 5, both reserve 4). Behaviour improved; the test failed (mockall 0.15):

```text
thread 'tests::with_a_mock' (3544000) panicked at examples/fakes.rs:9:18:
MockInventory::available: Expectation(var == "A-1") called 0 time(s) which is fewer than expected 1
```

A reviewer's comments on the test, not the change:

1. **It tests the conversation, not the outcome.** It asserts which methods were called, in which numbers, and never whether stock went down. A correct refactor broke it, and a wrong one (reserving 2 of a SKU with 1 in stock) would have passed, because the mock returns `Ok(())` to anything.
2. **The mock has no behaviour.** `returning(|_| Ok(5))` is a hard-coded answer. The test cannot notice that two reservations exceed the stock, which is the bug the refactor fixed.
3. **The seam exists only for the test.** `#[cfg_attr(test, automock)]` is fine, but the production code was not designed around the trait; it was bolted on so that something could be mocked.

The idiom is a **fake**: an in-memory implementation of the same trait that keeps the real store's behaviour, used by tests that assert on results. The same test against one:

```rust
#[test]
fn with_a_fake() {
    let mut inv = InMemoryInventory::with(&[("A-1", 5)]);
    assert_eq!(place_order(&mut inv, &[("A-1", 2)]), Ok(()));
    assert_eq!(inv.available("A-1"), Ok(3));
}
```

It passed before the refactor and after it. The rest of this lesson builds out from there: where Rust tests live and what `cargo test` actually does, async and time, handlers without a socket, fakes and when a mock is still right, real databases, properties, snapshots, and keeping the suite fast and deterministic. What to test at which level, the pyramid and its critics, is in [testing strategy](/learn/senior-craft/software-craft/testing-strategy); this lesson is the Rust mechanism.

## Where tests live, and what `cargo test` builds

The Rust Programming Language's chapter "Test Organization" gives the two homes.

**Unit tests** go in the file they test, in a module annotated `#[cfg(test)]` (conventionally `mod tests`), compiled only by `cargo test`. Because `tests` is a child module, it can call private functions; the Book's position is that Rust allows it and nothing compels you either way. This app's `migrate.rs` keeps its four `plan` tests beside `plan`, and `state.rs` tests `redact_credentials` the same way, both pure functions with no I/O.

**Integration tests** go in `tests/`. Each file there is compiled as a separate crate that uses your library like any other dependency, so it sees only the public API. Helpers shared between them go in `tests/common/mod.rs`, not `tests/common.rs`: files in subdirectories of `tests/` are not compiled as test crates of their own, so `common` does not appear as an empty test binary. A binary-only crate (`src/main.rs` with no `src/lib.rs`) cannot be integration-tested at all, which is one reason services put almost everything in a library and keep `main.rs` thin. This app does: `crates/api` has `src/lib.rs`, and its four integration files (`api.rs`, `ai.rs`, `grading_service.rs`, `shutdown.rs`) use it as `ascend_api`, the way any other crate would.

**Doc tests** are the code blocks in `///` comments, compiled and run by `rustdoc` as tested examples. They keep examples honest; they are a poor place for edge cases.

The Cargo Book ("cargo test", "Target Selection") lists what a plain `cargo test` builds: the library, binaries, examples (only to check they compile), the library and binaries as unit tests, every integration test, and the library's doc tests. Test executables run one after another; within each, libtest runs tests on several threads, and `--test-threads` sets how many (`-j` only affects building).

One crate per file has a price, because each test crate recompiles and links against everything it uses. Measured here with a small axum library and 20 identical `oneshot` tests (cargo 1.98.1, debug, `-j 4`, three rebuilds after changing one line of the library, Ryzen 9 9950X3D under WSL2):

| Layout | Rebuild after a library change | Test binaries run | `target/debug/deps` |
|---|---|---|---|
| One file in `tests/` with 20 tests | 0.37 to 0.39 s | 3 (unit, integration, doc) | 193 MB |
| 20 files in `tests/`, one test each | 1.63 to 1.84 s | 22 | 688 MB |

Four to five times the rebuild and three and a half times the disk, for the same tests. Large projects therefore keep one integration crate (a `tests/it/main.rs` with submodules, or a few files by theme) rather than a file per feature. This app's four files are themed, which is right; what a reviewer would push on is that `api.rs` and `ai.rs` each define their own complete `Config` literal and their own `MIGRATED` cell instead of sharing them from `tests/common/mod.rs`. Every new configuration field is two edits, and the two copies have already drifted (different client-IP prefixes, different grader setup).

`cargo nextest` is the main alternative runner. Its site describes it as a next-generation test runner, "up to 3× faster than `cargo test`", that runs each test in its own process for isolation, and says doctests are not supported (run them with `cargo test --doc`). Process-per-test means a test that leaks global state, or one that aborts, cannot affect its neighbours, which is exactly the property the exercise sandbox gives you. This repository does not use it: CI runs `cargo test --workspace`.

## Async tests and time

`#[tokio::test]` builds a runtime per test. Its documentation: the default is single-threaded, each test getting its own current-thread runtime; `flavor = "multi_thread"` (with the `rt-multi-thread` feature) gives a real pool. The current-thread default makes interleavings repeatable and still runs `tokio::spawn`, channels and `select!`.

`start_paused = true` (needs Tokio's `test-util` feature) starts the runtime with its clock paused. Whenever every task is waiting, the runtime advances the clock straight to the next timer, so sleeps and timeouts complete instantly and exactly:

```rust
#[tokio::test(start_paused = true)]
async fn backs_off_1_2_4_8_16_seconds() {
    let began = Instant::now();
    let mut calls = 0;
    let result: Result<(), &str> = with_backoff(6, async || {
        calls += 1;
        Err("unavailable")
    })
    .await;
    assert_eq!(result, Err("unavailable"));
    assert_eq!(calls, 6);
    assert_eq!(began.elapsed(), Duration::from_secs(1 + 2 + 4 + 8 + 16));
}
```

Thirty-one seconds of backoff, asserted to the second, and the whole test process took 2.6 to 2.9 ms of wall time here. Two rules make it work. Use `tokio::time::Instant` and `tokio::time::sleep`, never `std::time` or `std::thread::sleep`, which the paused clock cannot see. And the clock only advances when every task is idle, so a task spinning on the CPU holds time still. The shutdown exercise in [configuration and start-up](/learn/rust/services-in-rust/configuration-and-startup) uses this to check 25-second and 30-second deadlines in microseconds.

## Handlers without a socket: `oneshot`

An axum `Router` is a tower `Service`, so a test can call it directly: build the request, call `ServiceExt::oneshot`, read the response. No port, no server task, no sleep waiting for it to start. ([axum and tower](/learn/rust/services-in-rust/axum-and-tower) covers why the router is a service.)

```rust
/// Sends one request through the router, no socket involved.
async fn send(app: Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.oneshot(req).await.expect("the router is infallible");
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, body)
}
```

```rust
#[tokio::test]
async fn a_created_order_can_be_fetched() {
    let app = app(Arc::default());
    let (status, created) = send(
        app.clone(),
        post_json("/orders", json!({"sku": "A-1", "quantity": 2})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {created}");
    let id = created["id"].as_u64().expect("an id");

    let req = Request::get(format!("/orders/{id}"))
        .body(Body::empty())
        .unwrap();
    let (status, fetched) = send(app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched, json!({"id": id, "sku": "A-1", "quantity": 2}));
}
```

What each line is for. `oneshot` consumes the service, so the test clones the `Router` (cheap: it is reference-counted inside) for each request. `BodyExt::collect` from `http-body-util` drains the streaming body into bytes. The assertion on status prints the body on failure, because "expected 201, got 422" without the error message costs a debugging session. Comparing whole JSON values with `json!` checks the shape, including fields that should *not* be there. The request goes through every layer the router has, extractors and their rejections included, which is the point: a handler called as a plain function would skip them.

### This app's harness: the real router against a real Postgres

`crates/api/tests/api.rs` is the same idea at full scale, and its opening comment states the design:

```rust repo:crates/api/tests/api.rs
//! End-to-end API tests against a real Postgres, driving the production
//! router in-process with `tower::ServiceExt::oneshot`.
//!
//! Requires `TEST_DATABASE_URL` (CI provides a Postgres service). When it is
//! unset the tests print a notice and pass, so `cargo test` works offline;
//! when `CI` is set they fail instead, so CI can never pass by skipping.
//! Every test registers its own uniquely named user, so tests can share one
//! database and run in parallel.
```

`test_app_with` builds the production `AppState` and `app::build` router from a `Config` literal, a fixture curriculum in `tests/fixtures/content` and, when the runtimes are present, the real grader. Migrations run once per test binary (a `tokio::sync::OnceCell`), then each test gets its own pool. Isolation comes from data, not from a fresh database: each test registers a user with a UUIDv7 email, and each `TestApp` gets its own client IP (the rate limiter's state is shared through Postgres, so parallel tests from one address would throttle each other). Email goes to `Mailer::Memory`, an in-memory variant of the mailer that tests read back. Tests that touch global tables clean up in a way that survives a failure; the migration test that inserts a fake future migration says "the row is removed again before any assertion can fail" and does the delete before its `assert_eq!`.

It does not mock the database, and the reason is what the code under test is: SeaORM queries, SQL with `ON CONFLICT`, advisory locks, migrations and constraints. A mock of the database would test that the code calls the methods it calls. The real Postgres tests that the queries mean what the authors think, that the unique index refuses a duplicate, and that two replicas booting at once do not both migrate. The [testing the system](/learn/case-study-ascend/shipping/testing-the-system) case study walks through what this suite caught.

## Test doubles without monkeypatching

Rust gives you exactly one way to substitute a dependency: the code under test must accept it as a parameter whose type is not fixed. So the seam has to be designed, and there are two shapes ([traits, generics and `dyn`](/learn/rust/traits-and-api-design/traits-generics-and-dyn) covers the dispatch trade-off):

| Seam | Production code | What a test passes | Cost |
|---|---|---|---|
| Generic parameter, `fn place_order(inv: &mut impl Inventory, …)` or `struct Service<S: Store>` | Monomorphised, no indirection | The fake type | The type parameter spreads to everything that holds a `Service<S>` |
| Trait object, `Arc<dyn Store>` in the application state | One virtual call per method; async methods need boxing or `async-trait` for `dyn` | `Arc::new(FakeStore::default())` | Slightly slower calls; a simpler type everywhere |
| An enum with a test variant, as this app's `Mailer` | A `match` per call | `Mailer::Memory(…)` | Test code ships in the production binary; fine for one or two collaborators |

This app picked the third for its mailer:

```rust repo:crates/core/src/email.rs
/// Development: write the message to the log.
Log,
/// Tests: keep every message.
Memory(Arc<Mutex<Vec<Email>>>),
```

For a service with a handful of external collaborators (payment provider, email, object storage, another service), `Arc<dyn Trait>` in the state is the common choice: the virtual call costs nanoseconds against an I/O call measured in milliseconds.

### Fakes, and when a mock is still right

A **fake** is a working implementation with a shortcut: memory instead of Postgres, a map instead of S3. The fake from the opening:

```rust
fn reserve(&mut self, sku: &str, quantity: u32) -> Result<(), InventoryError> {
    let on_hand = self
        .stock
        .get_mut(sku)
        .ok_or_else(|| InventoryError::UnknownSku(sku.to_string()))?;
    let Some(left) = on_hand.checked_sub(quantity) else {
        return Err(InventoryError::Insufficient {
            sku: sku.to_string(),
            available: *on_hand,
        });
    };
    *on_hand = left;
    Ok(())
}
```

Fakes win three ways. Tests assert on outcomes (stock went from 5 to 3), so they survive refactors that keep the behaviour. One fake serves hundreds of tests, where each mock test re-scripts the conversation. And the fake has *state*, so sequences (reserve, then reserve again, then release) behave as they would against the real store.

Their risk is drift: a fake that does not refuse a duplicate email while Postgres does lets a bug through every test. The remedy is a **contract test**: one suite of checks, generic over the trait, that runs against the fake in unit tests and against the real implementation in the integration suite. If both pass the same suite, the fake is a faithful stand-in. The first exercise is that suite, turned around.

A **mock** (`mockall`, whose documentation calls it a powerful mock object library) generates `expect_*` methods with argument predicates, call counts and canned returns, and fails when the expected calls do not happen. It is the right tool when the interaction *is* the behaviour and there is no outcome to inspect: that a payment provider was called exactly once with the idempotency key, that a cache was not consulted on a forced refresh, that a retry layer stopped after three attempts. Even then a recording fake (this app's `Mailer::Memory`, which keeps every email it was asked to send) often reads better, because the test asserts on the list of things that happened rather than scripting them in advance.

## Real dependencies: databases and containers

For code whose correctness lives in SQL, test against the real database. The patterns, from cheapest to most isolated:

| Pattern | Isolation | Cost per test | Catches |
|---|---|---|---|
| Shared database, unique data per test (this app) | By convention: tests must not touch each other's rows or global tables | A pool per test | Most query bugs; not tests that need an empty table |
| A transaction per test, rolled back at the end | Strong, invisible to other tests | Almost nothing | Not code that commits or opens its own transactions, or needs two connections |
| A database per test, created from a migrated template (`CREATE DATABASE … TEMPLATE …`) | Complete | Tens of milliseconds per database | Everything, including migrations and global tables |
| A container per suite (`testcontainers`) | Complete, and no shared Postgres needed | Seconds to start; needs a Docker daemon | Version-specific behaviour, extensions |

`testcontainers` describes itself as a library for integration testing against Docker containers from within Rust; a container is removed when its handle is dropped. It is how a suite runs against the exact Postgres version production uses without asking developers to install it. This app chose a shared Postgres from `make db` locally and a CI service container, plus unique data, because its tests need several connections, real commits and advisory locks, which rules out the rolled-back transaction. sqlx's `#[sqlx::test]` attribute (sqlx 0.9) automates the third pattern: it creates a new test database per test, applies the `migrations` folder if there is one, and drops the database when the test succeeds, keeping it after a failure for debugging. The [databases with sqlx and SeaORM](/learn/rust/services-in-rust/databases-with-sqlx-and-seaorm) lesson covers the query side.

## Property-based testing

An example-based test checks the inputs you thought of. A property-based test states something that must hold for *all* inputs, generates hundreds of them, and when one fails, shrinks it to the simplest input that still fails. `proptest` (1.12) is the common crate; its documentation describes it as Hypothesis-like property-based testing and shrinking. `quickcheck` is the older alternative, with generation tied to a type's `Arbitrary` implementation rather than to explicit strategies.

A duration parser for a `?timeout=1h30m` parameter, and two properties:

```rust
proptest! {
    #[test]
    fn formatting_then_parsing_gives_back_the_input(secs in 0u64..1_000_000) {
        prop_assert_eq!(parse_duration(&format_duration(secs)), Ok(secs));
    }

    #[test]
    fn the_parser_never_panics(text in "[0-9]{1,20}[hms]") {
        let _ = parse_duration(&text);
    }
}
```

The first version of the parser computed each part as `'h' => n * 60 * 60`. The round trip passed; the second property did not (output trimmed of the panic lines printed during shrinking):

```text
thread 'tests::the_parser_never_panics' (3463345) panicked at examples/duration_prop.rs:59:5:
Test failed: attempt to multiply with overflow.
minimal failing input: text = "5130000000000000h"
	successes: 15
	local rejects: 0
	global rejects: 0
```

The generator found an overflowing number within 16 cases, then shrinking replaced digits with zeros until any further simplification passed: 5,130,000,000,000,000 is just above `u64::MAX / 3600`, the real boundary. A request with `?timeout=5130000000000000h` would have panicked the handler in a debug build and silently wrapped to a wrong duration in release. The fix is checked arithmetic that turns overflow into an error:

```rust
let unit = match c {
    'h' => 3600,
    'm' => 60,
    's' => 1,
    other => return Err(ParseError::BadUnit(other)),
};
total = n
    .checked_mul(unit)
    .and_then(|part| total.checked_add(part))
    .ok_or(ParseError::TooLarge)?;
```

proptest also wrote the failing case to a `proptest-regressions/` file and replays it first on every later run; commit that file so the regression stays tested.

Properties worth writing in a service:

- **Round trips**: `parse(format(x)) == x`, `deserialize(serialize(x)) == x` for every request and event type, `decode(encode(x)) == x` for cursors and tokens.
- **Invariants**: the parser never panics on any input; pagination never returns an item twice; a balance never goes negative after any sequence of operations.
- **A model**: run random operation sequences against the real implementation and a trivially correct one (a `Vec`, a `HashMap`) and compare after each step. This is how you test a cache, a rate limiter or a state machine, and it is what a contract test becomes when the inputs are generated.

## Snapshot testing

Some outputs are too big to write as an expected value by hand and too important to leave unchecked: JSON response bodies, error messages, rendered emails. A snapshot test records the output once, stores it in a file next to the test, and fails when it changes. `insta` (1.49) is the crate the ecosystem uses; its `json` feature adds `assert_json_snapshot!` and its `redactions` feature lets you replace values that change on every run:

```rust
#[test]
fn insufficient_stock_body() {
    let body = insufficient_stock("A-1", 3, "c65cdeae-eaf5-41f4-a2bc-635aeda359a6");
    insta::assert_json_snapshot!(body, { ".request_id" => "[request id]" });
}
```

The first run wrote `snapshots/snapshot__tests__insufficient_stock_body.snap`:

```text
---
source: examples/snapshot.rs
expression: body
---
{
  "code": "insufficient_stock",
  "message": "only 3 of A-1 left",
  "request_id": "[request id]"
}
```

Then someone reworded the message, and the test failed with a diff:

```text
-old snapshot
+new results
────────────┬───────────────────────────────────────────────────────────────────
    1     1 │ {
    2     2 │   "code": "insufficient_stock",
    3       │-  "message": "only 3 of A-1 left",
          3 │+  "message": "A-1: 3 left in stock",
    4     4 │   "request_id": "[request id]"
    5     5 │ }
────────────┴───────────────────────────────────────────────────────────────────
To update snapshots run `cargo insta review` or set `INSTA_UPDATE=always`
```

insta wrote the new output to a `.snap.new` file beside the old one, and `cargo insta review` (from the separate `cargo-insta` tool) shows each change to accept or reject. Its documentation says the default update mode does not write snapshot files on CI, so an unreviewed change fails the build rather than updating itself.

The discipline is all in review. A snapshot test is only as good as the person who accepted the snapshot: `cargo insta accept` on forty changed files is "the tests pass because I said so". Keep snapshots small and focused (one response, not a page of them), redact what is not deterministic (ids, timestamps, durations), and treat a changed `.snap` in a pull request as a change to the API, reviewed line by line. Snapshots are excellent for "this error body must not change by accident" and poor for logic, where an explicit assertion says what matters.

## Test data builders

Tests need valid domain objects, and constructing a struct with eight fields in every test buries the one field the test is about. A builder with defaults keeps each test to what it varies:

```rust
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Pending,
    Paid,
    Shipped,
}

#[derive(Debug, Clone)]
pub struct Order {
    pub id: u64,
    pub user_id: u64,
    pub lines: Vec<(String, u32)>,
    pub coupon: Option<String>,
    pub status: Status,
}

/// A valid order with every field defaulted; tests change only what they test.
pub struct OrderBuilder(Order);

impl OrderBuilder {
    pub fn new() -> Self {
        OrderBuilder(Order {
            id: 1,
            user_id: 7,
            lines: vec![("A-1".to_string(), 1)],
            coupon: None,
            status: Status::Pending,
        })
    }

    pub fn paid(mut self) -> Self {
        self.0.status = Status::Paid;
        self
    }

    pub fn coupon(mut self, code: &str) -> Self {
        self.0.coupon = Some(code.to_string());
        self
    }

    pub fn build(self) -> Order {
        self.0
    }
}
```

`OrderBuilder::new().paid().coupon("SPRING10").build()` says what the test is about. When `Order` gains a field, one constructor changes instead of every test. This app's `api.rs` has the HTTP-level equivalent: `register()` returns a fresh user's session cookie, so a test that needs a signed-in learner says so in one line.

## Flaky tests and their causes

A flaky test fails sometimes with no code change. Each cause has a mechanism and a fix:

| Cause | Mechanism | Fix |
|---|---|---|
| Real time | `sleep(100ms)` "for the server to start"; a timeout that a loaded CI machine exceeds | Paused Tokio time; wait for a condition (the listener is bound before the server task is spawned), never for a duration |
| Ordering | `HashMap` iteration order is randomised and differs between runs; tests assume an order | Sort before comparing, or compare sets; `BTreeMap` where order is part of the contract |
| Shared state | Parallel tests share a database, a global, an environment variable | Unique data per test (this app); never `set_var` in tests, which is `unsafe` in the 2024 edition for exactly this reason; inject configuration as the configuration lesson's `from_lookup` does |
| Ports | A fixed port is taken by another test, or by another process on the machine | Bind `127.0.0.1:0` and read `local_addr()`, as this app's `shutdown.rs` and `grading_service.rs` do |
| Concurrency | A race shows up one run in fifty on a multi-threaded runtime | Make the interleaving deterministic (current-thread runtime, `Notify` gates as in `shutdown.rs`), then test each ordering on purpose |

Retrying a flaky test until it passes hides the one class of failure that is a real bug: a race. Quarantine it, find the cause, fix the test or the code.

## CI and the cost of slow tests

This repository's CI runs `cargo fmt --check`, `cargo clippy --workspace --all-targets` and `cargo test --workspace` with `RUSTFLAGS: -D warnings`, against a Postgres service container, with `CI` set so the database tests cannot skip. `-D warnings` applies to test code too, so an unused import in a test fails the build like one in production code.

Coverage is one command away with `cargo-llvm-cov`, which its README describes as a Cargo subcommand for LLVM source-based code coverage (`-C instrument-coverage`); it produces summaries, HTML and LCOV, works with `cargo nextest`, and covers doctests only on nightly. Use coverage to find code no test reaches, especially error branches, not as a percentage to hit: a line executed by a test that asserts nothing counts as covered.

Slow tests cost more than their minutes. A suite that takes ten minutes is run before pushing and not between edits, so failures arrive in batches and are harder to attribute. The levers, in the order they usually pay: share expensive setup per binary (this app's `OnceCell` migration and `OnceLock` grader), keep integration tests in few crates (the table above), use paused time instead of sleeps, and move pure logic out of the database tests into unit tests.

## Try it locally

`proptest` and `insta` are not in the exercise sandbox, so try them on your machine:

```bash
cargo new --lib durations && cd durations
cargo add --dev proptest
cargo add --dev insta --features json,redactions
cargo add serde --features derive
cargo install cargo-insta
```

1. Put `format_duration` and `parse_duration` from this lesson in `src/lib.rs`, with the first version's `'h' => n * 60 * 60` arm, and the two properties in a `#[cfg(test)] mod tests` with `use proptest::prelude::*;`. `cargo test` fails `the_parser_never_panics` with a `minimal failing input` just past an overflow boundary (`u64::MAX / 3600` hours or `u64::MAX / 60` minutes: a run here found `"310000000000000000m"`; yours will differ) and creates `proptest-regressions/lib.txt`.
2. Apply the checked-arithmetic fix. `cargo test` passes, and replays the saved case first.
3. Add `ErrorBody`, `insufficient_stock` and the snapshot test. The first `cargo test` fails with `stored new snapshot …snap.new`; `cargo insta review` shows the JSON and asks you to accept it. Run `cargo test` again: it passes.
4. Change the message's wording and run `cargo test`: the diff above, and a new `.snap.new` to accept or reject.

## What the community settled on, and where it still argues

Settled: unit tests in `#[cfg(test)] mod tests` beside the code, integration tests in `tests/` against the public API, `tests/common/mod.rs` for helpers; `#[tokio::test]` with paused time for anything time-based; handler tests through `oneshot` on the real router; `proptest` for parsers and invariants; `insta` for large stable outputs; no global mutable state in tests.

Still argued:

- **Mocks.** `mockall` is widely used, and some codebases test almost everything through generated mocks. The counter-position, which this course takes, is the one the opening demonstrated: mocks couple tests to call sequences, fakes couple them to behaviour. Use mocks for interactions that are the behaviour.
- **Testing private functions.** The Book allows it; many teams prefer to test through the public API so that internals can change freely. A reasonable line: test private functions when they are pure and tricky (this app's `migrate::plan`), and through the API otherwise.
- **The database in the unit suite.** Some teams keep `cargo test` database-free and run database tests in a separate job; this app runs them in the same command, skipping locally without `TEST_DATABASE_URL` and failing in CI. The second is simpler as long as the skip is impossible in CI.
- **nextest.** Faster and more isolated, at the cost of a second tool and no doctests; teams with large suites mostly adopt it.

## When to break the rule

- **A third-party API you cannot call from tests**: answer from a local stub server that speaks its protocol, as this app's `ai.rs` does with a small axum router standing in for the model provider's Messages API (streamed replies included), rather than mocking the client library's methods.
- **Tests that need a real socket**: graceful shutdown, streaming, keep-alive. `oneshot` cannot show a connection being refused; this app's `shutdown.rs` binds `127.0.0.1:0` and talks raw HTTP over `TcpStream`.
- **A legacy module with no seams**: a characterisation test (a snapshot of its current output for a range of inputs) is the first step before refactoring it toward one.

## How it fails in production

**Symptom: a bug reaches production in code with "full" test coverage; every test of the failing path used a mock.** Diagnosis: the mocks returned what the authors expected the dependency to return, not what it does: a mocked store that never returns a unique-violation, a mocked HTTP client that never times out. Fix: fakes with real behaviour, verified against the real implementation by a contract test, and integration tests for the code whose correctness is in the dependency.

**Symptom: CI fails one run in twenty on a test nobody touched, and the team has added `#[ignore]` or a retry.** Diagnosis: real sleeps, a fixed port, a shared row or a `HashMap` order (the table above). Fix: the deterministic replacement for each, then remove the retry; a test that is allowed to fail does not protect anything.

**Symptom: a client integration breaks after a release, although the error-response snapshots were updated in the same pull request.** Diagnosis: the snapshots changed, and the reviewer accepted them as noise. Fix: treat snapshot changes as API changes, keep them small enough to read, and pair them with a contract-level assertion on the fields clients depend on (`code` above all).

## What a reviewer flags

- **A mock whose expectations restate the implementation** (`times(1)` on every call). Assert on the outcome with a fake, or on the one interaction that matters.
- **`std::thread::sleep` or a real `tokio::time::sleep` in a test** waiting for something. Wait for the condition, or pause time.
- **A fixed port or a fixed temp path.** Bind port 0; use a unique directory.
- **`std::env::set_var` in a test.** Inject configuration.
- **A test helper copied between integration test files.** Move it to `tests/common/mod.rs`.
- **A new integration test file per feature.** Add a module to an existing test crate.
- **An accepted snapshot nobody read**, or one that contains a timestamp or an id. Review it; redact it.
- **A parser or decoder with only example tests.** Add a "never panics" property and a round trip.

## Exercises

```exercise
id: fake-keeps-the-contract
title: "Fix it: a fake that keeps the real store's contract"
prompt: |
  The service's unit tests use `InMemoryAccounts` instead of Postgres. It is the lazy kind of
  fake: it accepts the same email twice, lets a withdrawal take more than the balance (it clamps
  at zero instead), and a transfer to an account that does not exist takes the money out of the
  first account and puts it nowhere. Every one of those is something the Postgres store refuses,
  so tests that pass against this fake prove nothing about production.

  The test file is the contract every `AccountStore` keeps; the integration suite runs the same
  checks against Postgres. Make the fake pass it:

  - an email can be registered once, whatever its case (`EmailTaken`), and a refused
    registration does not use up an id;
  - a withdrawal larger than the balance fails with `InsufficientFunds { available, requested }`
    and changes nothing;
  - a transfer is all or nothing: if any part of it would fail, no balance changes.

  Leave `Account`, `StoreError` and the `AccountStore` trait as they are. Done when the tests pass
  and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Account {
        pub id: u64,
        pub email: String,
        pub balance_cents: u64,
    }

    #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
    pub enum StoreError {
        #[error("account {0} not found")]
        NotFound(u64),
        #[error("{0} is already registered")]
        EmailTaken(String),
        #[error("insufficient funds: {available} available, {requested} requested")]
        InsufficientFunds { available: u64, requested: u64 },
    }

    /// The accounts table. In production this is Postgres: ids come from a
    /// sequence, a unique index on `lower(email)` refuses duplicates, and
    /// `transfer` runs in one transaction. Leave the trait as it is.
    pub trait AccountStore {
        /// A new account with a zero balance. Ids start at 1 and increase by 1.
        /// An email can be registered once, whatever its case.
        fn create(&mut self, email: &str) -> Result<Account, StoreError>;
        fn get(&self, id: u64) -> Result<Account, StoreError>;
        fn deposit(&mut self, id: u64, cents: u64) -> Result<Account, StoreError>;
        /// Fails with `InsufficientFunds`, changing nothing, if the balance is
        /// lower than `cents`.
        fn withdraw(&mut self, id: u64, cents: u64) -> Result<Account, StoreError>;
        /// Moves `cents` from one account to another: all of it, or nothing.
        fn transfer(&mut self, from: u64, to: u64, cents: u64) -> Result<(), StoreError>;
    }

    /// The fake the service's unit tests use instead of Postgres.
    #[derive(Default)]
    pub struct InMemoryAccounts {
        accounts: HashMap<u64, Account>,
        last_id: u64,
    }

    impl AccountStore for InMemoryAccounts {
        fn create(&mut self, email: &str) -> Result<Account, StoreError> {
            self.last_id += 1;
            let account = Account {
                id: self.last_id,
                email: email.to_string(),
                balance_cents: 0,
            };
            self.accounts.insert(account.id, account.clone());
            Ok(account)
        }

        fn get(&self, id: u64) -> Result<Account, StoreError> {
            self.accounts
                .get(&id)
                .cloned()
                .ok_or(StoreError::NotFound(id))
        }

        fn deposit(&mut self, id: u64, cents: u64) -> Result<Account, StoreError> {
            let account = self.accounts.get_mut(&id).ok_or(StoreError::NotFound(id))?;
            account.balance_cents += cents;
            Ok(account.clone())
        }

        fn withdraw(&mut self, id: u64, cents: u64) -> Result<Account, StoreError> {
            let account = self.accounts.get_mut(&id).ok_or(StoreError::NotFound(id))?;
            account.balance_cents = account.balance_cents.saturating_sub(cents);
            Ok(account.clone())
        }

        fn transfer(&mut self, from: u64, to: u64, cents: u64) -> Result<(), StoreError> {
            self.withdraw(from, cents)?;
            self.deposit(to, cents)?;
            Ok(())
        }
    }
test_file:
  rust: |
    //! The contract every `AccountStore` keeps. The integration suite runs the
    //! same checks against the Postgres store; here they run against the fake.
    use exercise::*;

    fn store() -> InMemoryAccounts {
        InMemoryAccounts::default()
    }

    /// A store with one account holding `cents`.
    fn funded(cents: u64) -> (InMemoryAccounts, u64) {
        let mut s = store();
        let id = s.create("ada@example.com").expect("create").id;
        s.deposit(id, cents).expect("deposit");
        (s, id)
    }

    fn balance(s: &InMemoryAccounts, id: u64) -> u64 {
        s.get(id).expect("the account exists").balance_cents
    }

    #[test]
    fn ids_start_at_one_and_balances_at_zero() {
        let mut s = store();
        let a = s.create("ada@example.com").expect("create");
        let b = s.create("grace@example.com").expect("create");
        assert_eq!((a.id, b.id), (1, 2));
        assert_eq!(a.balance_cents, 0);
        assert_eq!(s.get(2), Ok(b));
    }

    #[test]
    fn an_unknown_account_is_not_found() {
        let mut s = store();
        assert_eq!(s.get(9), Err(StoreError::NotFound(9)));
        assert_eq!(s.deposit(9, 100), Err(StoreError::NotFound(9)));
    }

    #[test]
    fn an_email_is_registered_once_whatever_its_case() {
        let mut s = store();
        s.create("ada@example.com").expect("the first registration");
        let again = s.create("Ada@Example.com");
        assert_eq!(
            again,
            Err(StoreError::EmailTaken("Ada@Example.com".to_string())),
            "the unique index on lower(email) refuses this in Postgres"
        );
    }

    #[test]
    fn a_failed_registration_does_not_use_up_an_id() {
        let mut s = store();
        s.create("ada@example.com").expect("create");
        let _ = s.create("ADA@example.com");
        let next = s.create("grace@example.com").expect("create");
        assert_eq!(next.id, 2, "ids are only assigned to accounts that exist");
    }

    #[test]
    fn withdrawing_too_much_fails_and_changes_nothing() {
        let (mut s, id) = funded(500);
        assert_eq!(
            s.withdraw(id, 800),
            Err(StoreError::InsufficientFunds {
                available: 500,
                requested: 800
            })
        );
        assert_eq!(
            balance(&s, id),
            500,
            "a refused withdrawal changed the balance"
        );
    }

    #[test]
    fn a_transfer_moves_money() {
        let (mut s, ada) = funded(500);
        let grace = s.create("grace@example.com").expect("create").id;
        assert_eq!(s.transfer(ada, grace, 200), Ok(()));
        assert_eq!((balance(&s, ada), balance(&s, grace)), (300, 200));
    }

    #[test]
    fn a_transfer_to_a_missing_account_moves_nothing() {
        let (mut s, ada) = funded(500);
        assert_eq!(s.transfer(ada, 42, 200), Err(StoreError::NotFound(42)));
        assert_eq!(
            balance(&s, ada),
            500,
            "the money left the account and arrived nowhere"
        );
    }

    #[test]
    fn an_overdrawing_transfer_moves_nothing() {
        let (mut s, ada) = funded(500);
        let grace = s.create("grace@example.com").expect("create").id;
        assert!(
            matches!(
                s.transfer(ada, grace, 800),
                Err(StoreError::InsufficientFunds { .. })
            ),
            "a transfer larger than the balance should be refused"
        );
        assert_eq!((balance(&s, ada), balance(&s, grace)), (500, 0));
    }
hints:
  - "`self.accounts.values().any(|a| a.email.eq_ignore_ascii_case(email))` answers \"is it taken?\" before an id is assigned."
  - "`balance.checked_sub(cents)` is `None` exactly when the withdrawal must be refused; `let Some(left) = … else { return Err(…) };` keeps the balance in scope for the error."
  - "A transaction checks everything before it changes anything. Make sure the destination exists, then withdraw (which can still refuse), then deposit."
time_limit_ms: 3000
```

```exercise
id: cases-that-catch-mutants
title: "Fix it: a table of cases that catches every broken policy"
prompt: |
  A client library retries failed HTTP calls with this policy:

  - attempts are counted from 1, and there are at most 3: after the third attempt, give up
    whatever the status;
  - 429 and 503 are retried for any request;
  - 500, 502 and 504 are retried only if the request is idempotent;
  - anything else (a success, any other 4xx, 501, ...) is final: give up.

  Your file holds the table-driven test data for it: `cases()` returns rows of `(status, attempt,
  idempotent) -> expected decision`. The test file runs your table against a correct
  implementation, where every row must pass, and against seven broken ones, each of which must fail
  at least one row. The current table has two rows and catches almost nothing.

  Add rows until every broken implementation is caught. Each test's name and message say what its
  broken implementation gets wrong. Leave `Decision` and `Case` as they are. Done when the tests
  pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Decision {
        Retry,
        GiveUp,
    }

    /// One row of the table: a failed attempt, and what the client should do
    /// next.
    #[derive(Debug, Clone, Copy)]
    pub struct Case {
        pub name: &'static str,
        /// The HTTP status the attempt got.
        pub status: u16,
        /// Which attempt that was, counting from 1.
        pub attempt: u32,
        /// Whether the request is safe to repeat (GET, PUT, or a POST with an
        /// idempotency key).
        pub idempotent: bool,
        pub expected: Decision,
    }

    /// The cases the retry policy's implementations are tested against.
    pub fn cases() -> Vec<Case> {
        vec![
            Case {
                name: "a busy server is retried",
                status: 503,
                attempt: 1,
                idempotent: true,
                expected: Decision::Retry,
            },
            Case {
                name: "a success is final",
                status: 200,
                attempt: 1,
                idempotent: true,
                expected: Decision::GiveUp,
            },
        ]
    }
test_file:
  rust: |
    use exercise::*;

    type Policy = fn(u16, u32, bool) -> Decision;

    /// The specification, implemented correctly.
    fn specification(status: u16, attempt: u32, idempotent: bool) -> Decision {
        if attempt >= 3 {
            return Decision::GiveUp;
        }
        match status {
            429 | 503 => Decision::Retry,
            500 | 502 | 504 if idempotent => Decision::Retry,
            _ => Decision::GiveUp,
        }
    }

    /// The cases on which `policy` disagrees with what the table expects.
    fn failing(policy: Policy) -> Vec<&'static str> {
        cases()
            .iter()
            .filter(|c| policy(c.status, c.attempt, c.idempotent) != c.expected)
            .map(|c| c.name)
            .collect()
    }

    fn assert_caught(policy: Policy, what_it_gets_wrong: &str) {
        assert!(
            !failing(policy).is_empty(),
            "every case passes on a broken implementation that {what_it_gets_wrong}: \
             add a case that tells it apart from the specification"
        );
    }

    #[test]
    fn every_case_agrees_with_the_specification() {
        for c in cases() {
            let got = specification(c.status, c.attempt, c.idempotent);
            assert_eq!(
                got, c.expected,
                "case {:?} expects {:?}, but the specification says {got:?}",
                c.name, c.expected
            );
        }
    }

    #[test]
    fn catches_an_off_by_one_attempt_limit() {
        fn broken(status: u16, attempt: u32, idempotent: bool) -> Decision {
            if attempt > 3 {
                return Decision::GiveUp;
            }
            specification(status, 1, idempotent)
        }
        assert_caught(broken, "allows a fourth attempt");
    }

    #[test]
    fn catches_retrying_a_non_idempotent_500() {
        fn broken(status: u16, attempt: u32, _idempotent: bool) -> Decision {
            specification(status, attempt, true)
        }
        assert_caught(broken, "retries 500, 502 and 504 for every request");
    }

    #[test]
    fn catches_ignoring_rate_limits() {
        fn broken(status: u16, attempt: u32, idempotent: bool) -> Decision {
            match status {
                429 => Decision::GiveUp,
                _ => specification(status, attempt, idempotent),
            }
        }
        assert_caught(broken, "gives up on a 429");
    }

    #[test]
    fn catches_retrying_every_5xx() {
        fn broken(status: u16, attempt: u32, idempotent: bool) -> Decision {
            match status {
                500..=599 if attempt < 3 && idempotent => Decision::Retry,
                _ => specification(status, attempt, idempotent),
            }
        }
        assert_caught(broken, "retries any idempotent 5xx, 501 included");
    }

    #[test]
    fn catches_a_503_that_ignores_the_limit() {
        fn broken(status: u16, attempt: u32, idempotent: bool) -> Decision {
            match status {
                503 => Decision::Retry,
                _ => specification(status, attempt, idempotent),
            }
        }
        assert_caught(broken, "retries a 503 however many attempts were made");
    }

    #[test]
    fn catches_retrying_client_errors() {
        fn broken(status: u16, attempt: u32, idempotent: bool) -> Decision {
            match status {
                400..=499 if attempt < 3 && idempotent => Decision::Retry,
                _ => specification(status, attempt, idempotent),
            }
        }
        assert_caught(broken, "retries idempotent 4xx responses such as 404");
    }

    #[test]
    fn catches_a_policy_that_never_retries() {
        fn broken(_status: u16, _attempt: u32, _idempotent: bool) -> Decision {
            Decision::GiveUp
        }
        assert_caught(broken, "never retries");
    }
hints:
  - "A broken implementation is caught by a row where it and the specification disagree. For \"allows a fourth attempt\", that is a retryable status on attempt 3."
  - "Boundaries catch mutants: a status just outside a retryable set (501, 404), the same status with `idempotent` true and false, and the last attempt."
  - "A small `const fn case(name, status, attempt, idempotent, expected) -> Case` keeps each row to one line."
time_limit_ms: 3000
```

## Senior signals

- You can say what `cargo test` builds and runs, why each file in `tests/` is a crate, and what that costs (four to five times the rebuild for twenty files, measured), and you share helpers through `tests/common/mod.rs`.
- You test handlers through the real router with `oneshot`, so extractors, rejections and middleware are part of the test, and you reserve real sockets for behaviour only a socket shows.
- You design seams (a trait parameter, `Arc<dyn Trait>` in state) where a dependency is external, and you fill them with fakes that keep real behaviour, checked against the real implementation by a contract suite.
- You use a mock only when the interaction is the behaviour, and you can show a refactor that breaks a mock test and not a fake one.
- You test code whose correctness lives in SQL against a real database, and you can choose between unique data, rolled-back transactions, a database per test and containers.
- You write properties (round trips, never-panics, model comparison) for parsers and state machines, and you commit the regression file.
- You review snapshot changes as API changes, and you remove the cause of a flaky test rather than retrying it.

## Check yourself

```quiz
- q: |-
    With Tokio's `test-util` feature, what does this test print, and roughly how long does it take to run?

    ```rust
    use std::time::Duration;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn an_hour() {
        let began = Instant::now();
        tokio::time::sleep(Duration::from_secs(3600)).await;
        println!("{:?}", began.elapsed());
    }
    ```
  options: ["It never finishes, because a paused clock waits for `advance`", "`3600s`, in a few milliseconds, since the paused clock jumps ahead", "`3600s`, after about an hour, since sleeps are real in tests", "`0ns` at once, because a paused clock never advances at all"]
  answer: 1
  explanation: >-
    With the clock paused, when every task is waiting the runtime advances time to the next timer, so the sleep completes immediately and tokio::time::Instant reports exactly one hour. It would not work with std::time::Instant or std::thread::sleep, which the paused clock cannot see. Explicit advance is available but not needed: auto-advance happens whenever the runtime is idle.
- q: >-
    A crate has a private function fn parse_retry_after(value: &str) -> Option<Duration> in src/client.rs. Where can a test call it directly?
  options: ["In `tests/common/mod.rs`, since helpers there can reach private items", "In `tests/client.rs`, since integration tests see the whole crate", "In a doc test on the function, since doc tests compile inside the module", "In a `#[cfg(test)] mod tests` inside `src/client.rs`, a child module"]
  answer: 3
  explanation: >-
    A unit test module is a child of the module it tests, and child modules can use private items of their ancestors, so tests inside src/client.rs can call it. Each file in tests/ is a separate crate that sees only the public API, and tests/common/mod.rs is part of those crates. Doc tests are compiled as separate crates too, so they can only use public items.
- q: |-
    Reviewing a new integration test, which change do you ask for first?

    ```rust
    use axum::{Router, routing::get};

    async fn serve(addr: &'static str) {
        let app = Router::new().route("/health", get(|| async { "ok" }));
        let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
        axum::serve(listener, app).await.unwrap();
    }

    #[tokio::test]
    async fn health_is_ok() {
        tokio::spawn(serve("127.0.0.1:8080"));
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let conn = tokio::net::TcpStream::connect("127.0.0.1:8080").await;
        assert!(conn.is_ok(), "the server should be listening");
    }
    ```
  options: ["Start the server with `spawn_blocking`, since it runs for the whole test", "Drop the fixed port and the sleep: call the router with `oneshot` instead", "Check the response's status code in the `assert!`, not just the connection", "Use the multi-threaded flavour so the server gets a thread of its own"]
  answer: 1
  explanation: >-
    A fixed port collides with other tests and other processes, and a 200 ms sleep is a guess that a loaded CI machine will lose, so the test is flaky. A health check needs no socket: send the request through the router with oneshot. When a socket is required, bind port 0, read local_addr, and spawn the server after binding so no sleep is needed. Checking the status is worth doing but does not fix the flakiness; the runtime flavour and spawn_blocking do not address it either.
- q: >-
    A service's unit tests use a mockall mock of its OrderStore with times(1) expectations on every method. A refactor that batches two reads into one get_many call keeps the behaviour and breaks 30 tests. What does a reviewer suggest?
  options: ["Relax every expectation to `times(..)` so call counts no longer fail", "Add `get_many` expectations to all 30 tests and keep the mocks", "Delete the unit tests and rely on the integration suite against Postgres", "Replace the mock with an in-memory fake and assert on the outcomes"]
  answer: 3
  explanation: >-
    The tests broke because they assert on the conversation, not the result. A fake that implements OrderStore with real in-memory behaviour lets each test assert on what the service produced, so refactors that keep the behaviour keep the tests green; a contract suite keeps the fake honest against Postgres. Relaxing counts leaves tests that check almost nothing, updating 30 mocks repeats the problem at the next refactor, and losing fast unit tests is a cost, not a fix.
- q: >-
    proptest reports "minimal failing input: text = \"5130000000000000h\"" for a property that the parser never panics. What is the most useful next step?
  options: ["Turn the overflow into an error with checked arithmetic, keep the regression file", "Lower the strategy to at most 15 digits so the property passes again", "Run the property with more cases until the failure stops recurring", "Wrap the parser in `catch_unwind` inside the test so it cannot fail"]
  answer: 0
  explanation: >-
    Shrinking has already found the boundary: just above u64::MAX / 3600, where n * 3600 overflows, which a request parameter can reach. The fix is checked_mul and checked_add returning an error, and the proptest-regressions file should be committed so the case is replayed on every run. Narrowing the strategy or catching the panic hides a real crash path; more cases would only find more inputs with the same cause.
```
