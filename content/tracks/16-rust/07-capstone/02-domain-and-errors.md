---
slug: domain-and-errors
title: "Milestone 1: the job's state machine, validated values and the error type, with no I/O"
description: Build jobq's domain as types and pure functions, decide what the state enum, the validated newtypes, the backoff and the library's error type promise their callers, reproduce four mistakes the unit tests catch, and review your design against the reference's.
minutes: 25
difficulty: hard
tags: [rust, capstone, types, errors, thiserror, serde, languages]
---
Milestone 1 is the part of `jobq` that knows the rules and nothing else: which states a job can be in and how it moves between them, which values a client may choose, how long a failed job waits, and what can go wrong. No HTTP, no database, no clock. Every later milestone calls into it unchanged: the in-memory store and the Postgres store both apply these transitions, the API maps this error type to statuses, the worker reads these types off the wire. A mistake here is a mistake everywhere, and a good design here makes three of the next four milestones mostly plumbing.

It comes first for a second reason: it is the only milestone that is pure, so it is the only one whose tests run in milliseconds with no set-up. You write three files of the starter, `src/rules.rs`, `src/job.rs` and `src/error.rs`, and the check is the 22 unit tests beside the code:

```bash
cargo test --lib
```

```text
running 22 tests
test job::tests::a_job_runs_at_its_run_at ... FAILED
…
test rules::tests::worker_ids_are_1_to_128_bytes ... FAILED
…
thread 'job::tests::a_job_runs_at_its_run_at' (267419) panicked at src/rules.rs:44:9:
not yet implemented: milestone 1: accept 1 to 63 of a-z, 0-9, _ and -, starting with a letter or digit; otherwise a Violation that says so
…
test result: FAILED. 0 passed; 22 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

Read where they panic before you start. Thirteen of the sixteen tests in `job.rs` stop at `src/rules.rs:44`, `QueueName::try_from`, because the tests' helper builds a job on queue `"q"`. The order of work is in that line: the values first, then the job.

The types are given (the rest of the starter is written against them), and the starter's comments say that judging them is part of the exercise. This lesson is about that judgement. It draws on the whole of the module [Errors and types that carry meaning](/learn/rust/errors-and-types/errors-as-values) and on [Traits and API design](/learn/rust/traits-and-api-design/traits-generics-and-dyn). Budget four to six hours, an estimate that assumes you have done those modules' exercises.

## The decisions

### Where is the state machine, and can an invalid transition be written?

The spec's job has 14 members, and four of them are nullable: `result`, `last_error`, `lease_expires_at` and `worker`. The transliteration is a struct with those four as `Option`s and a `state: String` beside them, which is the JSON shape and the database row. It is also, in the words of [Make illegal states unrepresentable](/learn/rust/errors-and-types/make-illegal-states-unrepresentable), a struct that can hold states nobody meant: a queued job with a worker, a succeeded job with a lease, a running job without one. The suite would find some of those through the API; it would not find all.

The starter's `State` puts the data inside the variant that owns it: `Running(Lease)`, where a `Lease` is a worker and an expiry, and `Succeeded { result }`. The spec's rule "`worker` is non-null exactly when `state` is `running`" stops being something every transition must remember; it is what the type is. The nulls in the JSON fall out of a `match` at the edge (milestone 2), and the database's `CHECK` constraints repeat the rule for writers outside Rust (milestone 3).

The transitions are methods on `Job` that take `&mut self` and return `Result<(), Error>`. Two rules make them trustworthy. A refused transition changes nothing, so check first and write after; the stores rely on this, because they apply the transition to the stored job in place. And every transition takes `now` as an argument instead of reading the clock: the spec requires that all the times one operation writes come from one reading ("`lease_expires_at == updated_at + lease_seconds`", to the microsecond), and the tests need a fixed `T0` to be deterministic.

`last_error` stays an `Option<String>` outside the enum, and that is right too: the spec keeps it through retries and success, so it is not a property of any one state.

### Can a value that breaks a limit exist in memory?

Every rule in the spec's "Names and limits" table is a type in `rules.rs`: `QueueName`, `WorkerId`, `IdempotencyKey`, and four bounded integers (`MaxAttempts`, `Priority`, `ClaimLimit`, `LeaseSeconds`). Each is a newtype with a private field, built only through `TryFrom` (or `FromStr`, which forwards to it). That is "parse, don't validate" as the same lesson teaches it: a function that takes a `ClaimLimit` never checks it, because one that breaks the rule cannot be built.

The part that makes it hold at the boundary is in the derive: `#[serde(try_from = "String")]` on the names, `#[serde(try_from = "i64")]` on the integers. serde then deserialises the inner type and calls your `TryFrom`, so in milestone 2 a request body is validated as it is decoded, and the error carries your message. A plain `#[derive(Deserialize)]` on the newtype would accept anything ([serde in depth](/learn/rust/services-in-rust/serde-in-depth), "Validating at the boundary"). Why `i64` and not `u32`? Because JSON's `-1`, `2.5`, `"5"` and `true` should all be refused, and `-1` should be refused by your rule with your message ("must be from 1 to 20, not -1"), not by serde's "expected u32".

The error type of these conversions is `Violation`, a phrase that does not name the field. Only the caller knows whether the bad value came from the body's `max_attempts` or a header, so `Error::invalid(field, reason)` adds it there.

### What does `backoff` do at the edges?

`backoff(n) = min(2^(n-1), 300) × base` reads like one line of code, and it hides three edges. Attempt 0 cannot fail, so `n - 1` underflows if you write it naively. A large `n` overflows the power long before the cap applies. And `base` comes from configuration, up to 60 s, so the multiplication itself can overflow a `Duration`. The test asks for 20 ms × 1, 2, 4 … 256, then 300 and 300, for attempt 0 to return one base rather than panic, and for `backoff(u32::MAX, 60 s)` to be exactly five hours. The standard library's twins for this are the `saturating_` and `checked_` methods ([errors as values](/learn/rust/errors-and-types/errors-as-values), "What a panic is for"): decide what an out-of-range input should mean and say so in the code, instead of letting debug and release builds disagree.

### What can a caller match on, and what stays opaque?

`jobq::Error` is a `thiserror` enum with seven variants, and the starter gives you all of them, because the rest of the crate matches on them. Check them against [Library errors with `thiserror`](/learn/rust/errors-and-types/library-errors-with-thiserror) rather than accepting them:

- **One variant per move a caller makes.** `Invalid` (fix the request), `NotFound`, `NotCancellable`, `LeaseLost` (stop working on the job), `IdempotencyConflict`, `Unavailable` (try again later), `Internal` (nothing to do but report it). Those are the spec's error codes, and in milestone 2 they become statuses in one `match`.
- **The server-side causes are opaque.** `Unavailable` and `Internal` hold a `BoxError`, `Box<dyn Error + Send + Sync>`, marked `#[source]`. In milestone 3 the cause will be a `sqlx::Error`, and holding it by name would make sqlx part of the crate's public API ("Keeping a dependency's error type out of your API"). Their `Display` is fixed text, so that `to_string()` on them can never leak a connection string into a response.
- **`#[non_exhaustive]`**, so that adding a variant is not a breaking change for a caller outside the crate. Inside the crate it changes nothing: the HTTP layer's `match` still has to name every variant, which is what you want there.
- **`is_retryable()`** answers the question both the HTTP boundary and a client's retry loop ask, once, where the variant is defined ([errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary), "Retryable or permanent is part of the contract").

`anyhow` is a dependency of the starter, and it does not belong here: it is for the two `main`s, where nothing matches on the error ([application errors with `anyhow`](/learn/rust/errors-and-types/application-errors-with-anyhow), "Where the library/binary boundary sits").

### Which traits does each type implement, and why is `Job` not `Ord`?

A claim orders jobs by priority descending, then `run_at`, then `created_at`, then id. The tempting shape is `impl Ord for Job`, which makes `jobs.sort()` work. It would also make `Job`'s equality and ordering disagree (a job and the same job after a heartbeat would compare `Equal` while `==` says they differ) and promise that this is *the* order of jobs, when it is one order among several. The starter makes it a method, `claim_order(&self, other) -> Ordering`, used as `sort_by(Job::claim_order)`; [the standard traits](/learn/rust/traits-and-api-design/the-standard-traits), "`Ord`: a total order", has the contract that rules out the trait. The same lesson's derive policy explains the rest of the starter's derives: `Copy` on `JobId` and the bounded integers (small, no heap), not on the names; `Eq` and `Hash` on the names (they are map keys in milestone 2); no `Default` on `QueueName`, because there is no sensible empty queue name.

## Working through it

A sensible order, each step with the check that says it is done:

1. **The names.** `QueueName::try_from` and `WorkerId::try_from`. `cargo test --lib -- queue_names worker_ids` passes (several filters go after the `--`). Note that the worker rule counts bytes, not characters.
2. **The header.** `IdempotencyKey::from_header`: empty is `Ok(None)`, the spec says so. `cargo test --lib idempotency_keys`.
3. **The bounded integers**, inside the `bounded_int!` macro, so one body serves four types. `cargo test --lib bounded_integers` runs both integer tests.
4. **`backoff`**: `cargo test --lib backoff`. Now `cargo test --lib rules::` shows 6 passed.
5. **`error.rs`**: `invalid` builds the variant from `impl Into<Cow<'static, str>>` and `impl Display`; `is_retryable` is a `matches!`. Nothing tests them yet; milestone 2 will.
6. **The predicates**: `StateName::is_terminal`, `Lease::is_live`, `Job::new`, `lease_expired`, `has_attempts_left`, `is_ready`, `is_expired_for_good`. `cargo test --lib -- a_new_job a_job_runs states_have_names`.
7. **The transitions**: `claim`, `expire`, then `heartbeat`, `complete` and `fail`, which share one check (who holds a live lease), then `cancel`. The tests named for each pass one by one; `only_the_holder_of_a_live_lease_may_act` is the one to watch.
8. **The rest**: `claim_order`, `Stats::add`, `to_micros`. `cargo test --lib` shows 22 passed; `make lint` is clean.

### Reading a failing check

Here is a real failure, from a copy of the reference with one character changed in `Lease::is_live`: `now <= self.expires_at` instead of `now < self.expires_at`.

```text
test job::tests::an_expired_lease_is_ready_again_and_records_the_lost_attempt ... FAILED
test job::tests::an_expired_lease_on_the_last_attempt_is_dead ... FAILED
test job::tests::only_the_holder_of_a_live_lease_may_act ... FAILED
…
thread 'job::tests::an_expired_lease_is_ready_again_and_records_the_lost_attempt' (461661) panicked at src/job.rs:561:9:
a lease ends at expires_at exactly
thread 'job::tests::an_expired_lease_on_the_last_attempt_is_dead' (461662) panicked at src/job.rs:577:9:
assertion failed: job.is_expired_for_good(later)
thread 'job::tests::only_the_holder_of_a_live_lease_may_act' (461670) panicked at src/job.rs:607:13:
the holder after expiry: heartbeat
…
test result: FAILED. 13 passed; 3 failed; 0 ignored; 0 measured; 35 filtered out; finished in 0.00s
```

Three failures, one cause, and the way to find it is to read the messages before the code. All three are about time at the boundary: "a lease ends at expires_at exactly", "the holder after expiry". The tests use `T0 + MINUTE` for "later" and a one-minute lease, so "later" is `expires_at` to the nanosecond. That points at the comparison, and the comparison points at the spec, "Leases, retries and expiry": *A lease is live while `now < lease_expires_at`.* With `<=`, a worker could heartbeat at the very instant a claim is entitled to take the job back, and both would believe they hold it. When a message does not name the rule this directly, the test's name usually does; the spec sentence is then a search for the test's key words away.

## The traps

Four mistakes that compile, look reasonable and pass a quick test by hand, each reproduced in a copy of the reference with that one change.

**Converting with `as`.** The bounded integers' `TryFrom<i64>` written as `let v = n as $int;` followed by a range check. `-1` still fails, because it wraps to 4,294,967,295, which is out of range. But `4_294_967_297` wraps to `1` and is accepted as one attempt:

```text
---- rules::tests::bounded_integers stdout ----

thread 'rules::tests::bounded_integers' (450044) panicked at src/rules.rs:367:9:
nor do large ones
```

The strict lints catch this one before the test does: clippy reports `cast_possible_truncation` and `cast_sign_loss` on the macro (both in the `pedantic` group, which the starter turns on, and neither covered by its allowance), so `make lint` fails. `u32::try_from(n)` says what you meant.

**Counting characters.** `WorkerId` checked with `name.chars().count()`, which is Python's `len()`. The spec says 1 to 128 *bytes*, and 65 `é`s are 65 characters and 130 bytes:

```text
thread 'rules::tests::worker_ids_are_1_to_128_bytes' (479360) panicked at src/rules.rs:326:9:
assertion failed: "é".repeat(65).parse::<WorkerId>().is_err()
```

**Writing before checking.** `fail` that records `last_error` and only then asks whether the worker holds the lease. The refused call returns `LeaseLost`, correctly, and has already changed the job:

```text
---- job::tests::only_the_holder_of_a_live_lease_may_act stdout ----

thread 'job::tests::only_the_holder_of_a_live_lease_may_act' (463965) panicked at src/job.rs:616:13:
assertion `left == right` failed: another worker: a refused transition changes nothing
  left: Job { id: JobId(01a26faf-…), queue: QueueName("q"), state: Running(Lease { worker: WorkerId("w1"), … }), payload: {}, last_error: Some("x"), attempt: 1, … }
 right: Job { id: JobId(01a26faf-…), queue: QueueName("q"), state: Running(Lease { worker: WorkerId("w1"), … }), payload: {}, last_error: None, attempt: 1, … }
```

In milestone 2 this becomes a real bug: the memory store applies the transition to the stored job under its lock, so a stray `fail` from a worker that lost its lease overwrites the current holder's `last_error`. The same change in a copy of the reference serving milestone 2 on the memory store fails the suite from the outside:

```text
FAIL: test_only_the_lease_holder_may_act (m2_http.LeaseTest.test_only_the_lease_holder_may_act)
…
    self.assertEqual(self.ok(self.client.job(jid)), job, "refused requests change nothing")
…
-  'last_error': 'boom',
```

**The formula, transliterated.** `(base * 2_u32.pow(attempt - 1)).min(base * MAX_BACKOFF_FACTOR)`. It passes for attempts 1 to 11. At attempt 0 a debug build panics, and a release build is worse:

```text
thread 'rules::tests::backoff_doubles_from_the_base_up_to_300_bases' (464795) panicked at src/rules.rs:284:23:
attempt to subtract with overflow
```

```text
thread 'rules::tests::backoff_doubles_from_the_base_up_to_300_bases' (476288) panicked at src/rules.rs:400:9:
assertion `left == right` failed: attempt 0 cannot fail, but is not a panic
  left: 0ns
 right: 20ms
```

The second run is `cargo test --release`: overflow checks are off, `0 - 1` wraps to `u32::MAX`, `2^u32::MAX` wraps to 0, and the backoff is zero. A job that should wait would be retried at once, in a loop, only in production.

## Build it first. Then come back.

Write the three files until `cargo test --lib` reports 22 passed and `make lint` is clean. Then write your note, and read on.

## Reviewing against the reference

The reference is in `ascend/capstones/rust/reference/src`. Five of its choices, and the reason for each.

**The state carries its data**, as the starter gave it. Compare the enum with your transitions: did any of them need an `Option` that the enum could have held?

```rust repo:capstones/rust/reference/src/job.rs
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Waiting until `run_at`, then ready to be claimed.
    Queued,
    /// Held by a worker under a lease.
    Running(Lease),
    /// Completed. `result` is what the worker reported, `Value::Null` if it
    /// reported nothing.
    Succeeded {
        /// The worker's result.
        result: Value,
    },
    /// Failed without retry, out of attempts, or its lease expired on the last
    /// attempt.
    Dead,
    /// Cancelled while queued.
    Cancelled,
}
```

**One gate for three transitions.** `heartbeat`, `complete` and `fail` all begin with `self.held_by(worker, now)?`, which returns the lease itself when the worker holds a live one. Returning `&mut Lease` rather than a `bool` means the check and the access are one step: `heartbeat` extends `held.expires_at` through the reference it was given, and there is no second lookup that could disagree with the first.

```rust repo:capstones/rust/reference/src/job.rs
    /// The lease, if `worker` holds a live one; otherwise `LeaseLost`.
    fn held_by(&mut self, worker: &WorkerId, now: OffsetDateTime) -> Result<&mut Lease, Error> {
        match &mut self.state {
            State::Running(lease) if lease.worker == *worker && lease.is_live(now) => Ok(lease),
            _ => Err(Error::LeaseLost {
                id: self.id,
                worker: worker.clone(),
            }),
        }
    }
```

**Bounded integers by conversion, not by cast**, in a chain that reads as the rule: convert without wrapping, keep it if in range, wrap it in the newtype, otherwise the violation.

```rust repo:capstones/rust/reference/src/rules.rs
            fn try_from(n: i64) -> Result<Self, Violation> {
                <$int>::try_from(n)
                    .ok()
                    .filter(|v| (Self::MIN..=Self::MAX).contains(v))
                    .map($name)
                    .ok_or_else(|| out_of_range($min, $max, n))
            }
```

The macro is the choice a competent engineer might make differently. Four hand-written copies of its thirty-odd lines would be easy to read and easy to let drift apart. A generic `Bounded<const MIN: i64, const MAX: i64>` would avoid the macro, at the cost of type names like `Bounded<1, 20>` in every signature and error message, and a harder time giving each its own `Default` and documentation. The reference keeps the macro small (one pattern, no recursion) and documents it. [Macros, and when not to](/learn/rust/traits-and-api-design/macros-and-when-not-to) gives the test it has to pass, in "The order a reviewer applies before a macro is written": a function or a generic first, and `macro_rules!` only when what varies cannot be expressed as a type or a trait bound. Here the per-type facts (the integer type, `as`-free conversions from `i64`, the bounds in the documentation) are that kind of variation; whether four types are enough to justify a macro is the honest argument.

**A backoff with no overflow anywhere.** Stopping the shift at nine doublings is the detail: `2^9 = 512` already exceeds the cap of 300, so larger attempts cannot change the answer, and the shift can never overflow. The two multiplications saturate, so a configured base of a minute times 300 is five hours, not a panic.

```rust repo:capstones/rust/reference/src/rules.rs
pub fn backoff(attempt: u32, base: Duration) -> Duration {
    // 2^9 > 300, so the cap applies from the ninth doubling on; stopping the
    // shift there keeps it far from overflowing.
    let doublings = attempt.saturating_sub(1).min(9);
    base.saturating_mul(1 << doublings)
        .min(base.saturating_mul(MAX_BACKOFF_FACTOR))
}
```

**An error whose server-side variants say nothing.** The two variants that can carry a database's text hold it as a `source` and print fixed words.

```rust repo:capstones/rust/reference/src/error.rs
    /// The store did not answer in time. The same request may succeed later.
    #[error("the database did not answer in time")]
    Unavailable(#[source] BoxError),

    /// The store failed in a way the client can do nothing about.
    #[error("internal error")]
    Internal(#[source] BoxError),
```

The reference uses one error type for the whole crate. Sabrina Jewson's case for error types per operation, which the `thiserror` lesson presents, would give `heartbeat` a type with only `LeaseLost` in it, so a caller could not write an arm for `IdempotencyConflict` that never happens. The cost here would be six or seven types converging into one again at the HTTP boundary and in the store trait. For a crate whose every caller ends at the same `match`, one type is the better trade; for a library with independent callers, it would not be.

### The same milestone in Go

The Go reference's milestone 1 is `internal/job`, with the same transitions and tests, and the biggest difference is the one Go cannot avoid. With no sum types, the lease is two fields of `Job` whose zero values mean "not running":

```go repo:capstones/go/reference/internal/job/job.go
	RunAt          time.Time // not claimed before this
	LeaseExpiresAt time.Time // zero unless Running
	Worker         string    // empty unless Running
```

Every transition that leaves `running` must clear both (the Go reference has a `releaseLease` helper for it), and the rule lives in comments, methods and the schema's `CHECK`s. Go validates instead of parsing too: `Spec.Validate` and `ValidateQueue` return errors, and the values stay `string` and `int`. What Go gains is less ceremony per type; what it gives up is that a function taking a queue name cannot know it has been checked. The [Go track's lesson on this milestone](/learn/go/capstone/domain-and-errors) has its side.

## Self-review checklist

- [ ] No transition can leave a job running without a lease, or with a lease in any other state (the type, not a check).
- [ ] Every transition checks before it writes; a refused one leaves the job equal to what it was (`only_the_holder_of_a_live_lease_may_act`).
- [ ] No transition reads the clock; each takes `now`, and the times one call writes are equal where the spec says so.
- [ ] A lease is live while `now < expires_at`, strictly (SPEC "Leases, retries and expiry").
- [ ] Every limit in "Names and limits" is a newtype with a private field, built only through `TryFrom`/`FromStr`, and deserialised through the same path.
- [ ] No `as` between integer types in `rules.rs`; clippy's `pedantic` group is on and quiet.
- [ ] `WorkerId` counts bytes; `IdempotencyKey` treats an empty header as no key.
- [ ] `backoff` cannot panic or wrap for any `u32` attempt and any base up to a minute.
- [ ] `Error` variants are the spec's outcomes; server-side causes are a boxed `source` with fixed `Display` text; the enum is `#[non_exhaustive]`.
- [ ] No `unwrap`, `expect` or `panic!` outside tests, and no `anyhow` in the library.
- [ ] Claim order is a method, not an `Ord` impl, and it is total (ends with the id).
- [ ] Your note lists what you would change and which differences from the reference you kept, with reasons.

## Senior signals

- You model a lifecycle as an enum whose variants carry their own data, and can show which representable-but-meaningless states that removes.
- You keep the domain free of I/O and of the clock, so every rule is a pure function a test can pin to the microsecond.
- You read a failing test's message as a pointer to a sentence of the contract before you read the code.
- You treat integer edges (wrapping casts, `n - 1` at zero, release builds without overflow checks) as part of a function's specification, not as surprises.
- You design an error enum from the caller's moves, keep dependencies' errors out of its public shape, and can say when one crate-wide type beats one per operation.
- You can explain what Go's zero values cost compared with a sum type, and what Rust's newtypes cost compared with validation functions.

## Check yourself

```quiz
- q: |-
    A reviewer sees this conversion. Which comment matters?

    ```rust
    pub struct MaxAttempts(u32);

    impl TryFrom<i64> for MaxAttempts {
        type Error = String;

        fn try_from(n: i64) -> Result<Self, String> {
            let v = n as u32;
            if (1..=20).contains(&v) {
                Ok(MaxAttempts(v))
            } else {
                Err(format!("must be from 1 to 20, not {n}"))
            }
        }
    }
    ```
  options: ["Use an if-let chain instead of if/else for readability", "Negative input panics here, so check n < 0 first", "The `as` wraps: 4294967297 becomes a MaxAttempts of 1", "Return Option instead of Result, since there is one failure"]
  answer: 2
  explanation: >-
    An i64-to-u32 `as` cast keeps the low 32 bits, so 2^32 + 1 is accepted as 1 attempt; -1 happens to wrap out of range, which is why a quick test passes. clippy's pedantic cast_possible_truncation and cast_sign_loss flag it, and u32::try_from(n) is the fix. Nothing here panics, and a Result carrying the violation's message is what the API needs.
- q: >-
    Your fail() records last_error before checking the lease, and the unit test for it is the only one failing. In milestone 2, on the memory store, what does the suite's test_only_the_lease_holder_may_act report?
  options: ["A 500, because the store's lock was poisoned by the error", "That GET differs after the refused requests: last_error changed", "Nothing: the refused fail still answers 409 lease_lost", "That fail by another worker answered 200 instead of 409"]
  answer: 1
  explanation: >-
    The transition still returns LeaseLost, so the status is the right 409. But the store applies the transition to the stored job in place, so the job now carries the other worker's error message, and the test's final check, that GET returns exactly the job as claimed because refused requests change nothing, fails. Returning an Err does not poison a mutex; only a panic while it is held does.
- q: >-
    Which representation of a job makes "a queued job that has a worker" impossible to construct?
  options: ["worker: Option<WorkerId> set and cleared by every transition", "state: String checked against the five names when it is set", "state: StateName with worker: Option<WorkerId> and a debug_assert", "state: State where State::Running(Lease) holds the worker"]
  answer: 3
  explanation: >-
    Only when the worker exists inside the Running variant is there no place to put a worker in any other state. Every other option can hold the bad combination and relies on each transition to avoid it, which is the Go reference's situation, made safe there by discipline and CHECK constraints rather than by the type. A debug_assert only catches it in debug builds, after it was built.
- q: >-
    backoff is written as (base * 2_u32.pow(attempt - 1)).min(base * 300), and the job store calls it with attempt 0 by mistake. What happens?
  options: ["It returns base in both debug and release builds", "It panics in both builds, since pow checks for overflow", "It panics in debug builds and returns 0 ns in release builds", "It fails to compile, because attempt - 1 can underflow"]
  answer: 2
  explanation: >-
    Debug builds check arithmetic overflow and panic at attempt - 1. Release builds wrap: 0 - 1 is u32::MAX and 2 to that power wraps to 0, so the job is retried with no delay at all. The compiler cannot know attempt is 0, and only debug builds check. saturating_sub plus a capped shift gives one defined answer in both.
- q: >-
    A teammate adds `Database(#[from] sqlx::Error)` to jobq::Error so that store code can use `?` on queries. What is the strongest review comment?
  options: ["It makes sqlx part of the public API and lets its text reach clients", "thiserror cannot derive From for a type from another crate", "A variant per driver is right, but it should be boxed for size", "It should be #[error(transparent)] so the message is preserved"]
  answer: 0
  explanation: >-
    A public variant naming sqlx::Error ties the crate's semver to sqlx's and, through Display or a careless to_string(), puts driver text into responses. The reference wraps the cause in Internal or Unavailable as an opaque BoxError with fixed text, which also lets the store decide which failures are timeouts. thiserror derives From for foreign types fine; transparent would make the leak certain.
- q: >-
    WorkerId::try_from checks `(1..=128).contains(&name.chars().count())`. Which worker name does it wrongly accept?
  options: ["A name with a space in it", "129 ASCII letters", "An empty string", "65 copies of é"]
  answer: 3
  explanation: >-
    chars().count() counts Unicode scalar values, as Python's len() counts code points, but the spec's limit is 128 bytes; é is two bytes in UTF-8, so 65 of them are 130 bytes and 65 characters. The empty string and 129 ASCII letters are rejected either way, and the spec puts no restriction on spaces in a worker name.
```
