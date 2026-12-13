---
slug: domain-and-errors
title: "Milestone 1: the domain and its errors, with no I/O"
description: The first milestone of the Go capstone, the job's state machine, validation, backoff and error taxonomy as types and pure functions, with the decisions it forces, an order of work, a failing test read back to the specification, four traps reproduced for real, and a review against the reference and its Rust sibling.
minutes: 25
difficulty: hard
tags: [go, golang, capstone, state-machine, errors, validation, backoff, table-driven-tests]
---
The first milestone writes the one package that every other part of `jobq` will obey: `internal/job`. It holds the job, the rules by which it moves between states, the validation of every value a client chooses, the backoff, and the errors those rules produce. It does no I/O at all. No HTTP request, no SQL statement and no goroutine touches it, and every function that needs the time takes `now` as a parameter.

That is why it comes first. In milestone 2 the in-memory store applies these rules under a mutex; in milestone 3 the Postgres store applies the same rules between a `SELECT … FOR UPDATE` and an `UPDATE`; the HTTP layer maps their errors to statuses. If the rules are written once, here, and tested without a clock or a database, the later milestones only have to call them. If they are written into handlers and SQL instead, they exist twice and drift.

The check is the starter's own tests, which fail until you write the code:

```text
$ go test ./internal/job/
--- FAIL: TestNew (0.00s)
    --- FAIL: TestNew/run_at_defaults_to_now (0.00s)
panic: TODO(milestone 1): a queued job, created and updated now [recovered, repanicked]
…
FAIL	example.com/jobq/internal/job	0.005s
```

Done is that command printing `ok`, with `make lint` still clean. Expect three to five hours, as an estimate: the code is short, but the decisions below deserve the time.

## The decisions this milestone forces

The starter fixes the package's exported API: the `Job` struct, a method per transition, the validators, `Backoff` and the four sentinel errors, because the tests call them. What it leaves to you is how each behaves at its edges, and those are the questions a reviewer asks.

### Where is the state machine, and can an invalid transition be written?

The job's state is a `State string` with five constants, and the transitions are methods on `*Job`: `Claim`, `Expire`, `Heartbeat`, `Complete`, `Fail`, `Cancel`. That shape is what [designing types](/learn/go/errors-and-types/designing-types) arrives at for "a large state machine whose every transition depends on the variant": Go has no sum types, so the state lives in one struct with a status enumeration, the methods guard the transitions, and the gap shows as tests the Rust version would not need. The methods take a pointer receiver because they change the job; [methods and interfaces](/learn/go/the-go-way/methods-and-interfaces) explains why a value receiver here would compile and change a copy.

Can an invalid transition still be written? Yes: the fields are exported, so any package can set `j.State = job.Succeeded` on a queued job. The alternatives cost more than they buy here. Unexported fields with getters get in the way of the Postgres store, which scans rows into a `Job`, and Go prefers plain fields ([composition over inheritance](/learn/go/the-go-way/composition-over-inheritance), "Getters, setters and exported fields"). A sealed interface with one type per state would make "a queued job with a worker" unrepresentable, at the price of a type switch in every store and a `nil` variant nobody declared. So the invariant lives in the methods, the tests, and (from milestone 3) the schema's `CHECK` constraints. Zero values stand for "does not apply": a job that is not running has `Worker == ""` and a zero `LeaseExpiresAt`, which the HTTP layer turns into JSON `null`s.

`State` is a `string`, not an `iota` integer. Designing types gives the rule: pick a string when the wire value is the identity, and here it is the identity three times over, in JSON, in a database column and in a metric label. The zero value `""` is not a state, which is why `Stats.Add` must ignore what it does not recognise rather than guess.

### Does a refused transition leave the job exactly as it was?

Every transition that can refuse returns an error, and the starter's README adds a rule the stores depend on: a refused transition leaves the job exactly as it was. The in-memory store applies a transition to the job in its map, in place, under its mutex. If `Fail` writes `LastError` and then discovers that the caller does not hold the lease, the store returns `409 lease_lost` and keeps the half-applied change. So the shape of every transition is check, then mutate, with nothing assigned above the check.

The test suite is built to catch the opposite. `TestTransitions` applies one operation to a copy of a job and compares the whole job afterwards with `cmp.Diff`, so a transition that changes a field it should not fails as surely as one that forgets a field it should change:

```go repo:capstones/go/reference/internal/job/job_test.go
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got := tt.job
			err := tt.op(&got)
			if !errors.Is(err, tt.wantErr) {
				t.Fatalf("error = %v, want %v", err, tt.wantErr)
			}
			want := tt.job // a refused operation leaves the job as it was
			if tt.want != nil {
				tt.want(&want)
			}
			if diff := cmp.Diff(want, got); diff != "" {
				t.Errorf("job mismatch (-want +got):\n%s", diff)
			}
		})
	}
```

That is the [table-driven test](/learn/go/testing-and-tooling/table-driven-tests) idiom at its most useful: one loop, a case per transition and per refusal, `Fatalf` when the error is wrong (nothing after it means anything), and `cmp.Diff` reported as `(-want +got)`.

### Is validation parsing, or checking?

[JSON and APIs](/learn/go/services-in-go/json-and-apis) recommends "parse, don't validate": convert raw input once, at the boundary, into a type that cannot be wrong, so nothing downstream checks again. The starter asks for something more modest. `Spec` is a plain struct with exported fields, and `Spec.Validate` reports the first rule it breaks; `ValidateQueue`, `ValidateWorker`, `ValidateLimit`, `ValidateLease` and `ValidateFailure` check the values of the other requests. The API (milestone 2) decodes a body, builds a `Spec`, calls `Validate`, and hands only valid specs to the store.

With checking, a `Spec` that skipped `Validate` is still a `Spec`, and "the store creates a job from a valid spec" is a comment, not a type. The review below weighs the alternative. For now, decide what every validator returns: a `*ValidationError` naming the member at fault as the client spelled it (`max_attempts`, `Idempotency-Key`), with a reason that reads after the name.

### What does the backoff do at its edges, and where does the clock come from?

`Backoff(attempt, base)` is a pure function of two numbers: `min(2^(attempt-1), 300) × base`. The specification's formula looks like one line of code, and the one-line version is wrong twice, as the traps below show. Decide what happens at attempt 0 (no attempt has failed; the reference treats it as the first) and at attempts far beyond the cap.

The specification forbids jitter so the suite can check `run_at == updated_at + backoff(attempt)` to the microsecond. A production queue would add it: when a dependency goes down, every job that touched it fails in the same second and, without jitter, comes back in the same second ([idempotency and retries](/learn/system-design/building-blocks/idempotency-and-retries), "Retry storms, simulated"). Here that would mean passing a random source in, as `now` is passed in, so the function stays pure and testable; the suite's backoff test would then fail, which is the price of a contract that checks exact times.

Every transition takes `now time.Time` rather than calling `time.Now()`. That is the injected clock of [testing with dependencies](/learn/go/testing-and-tooling/testing-with-dependencies), "Time under test", applied to a domain: the tests state the instant, nothing sleeps, and the specification's rule that one operation reads the clock once becomes the store's job, not the domain's.

### Which errors exist, and what will the HTTP layer need from them?

The starter gives you the four sentinels, because the tests match on them, and the `ValidationError` type, because the API needs its `Field`. The decision is the taxonomy around them, and [errors are values](/learn/go/errors-and-types/errors-are-values), "Three shapes of error", is the guide:

- **Sentinels for conditions without data**: not found, not cancellable, lease lost, idempotency conflict. Callers test them with `errors.Is`, which still works after a store wraps them with `%w` and the job's id.
- **One type for bad input, because the caller needs data**: which member, and why. Callers extract it with `errors.AsType[*job.ValidationError]` (new in Go 1.26).
- **Everything else is the server's fault**, and the HTTP layer answers it with a fixed message.

What the HTTP layer will need from these in milestone 2: errors it can match through any amount of wrapping; messages written for an API client, since the API sends them as they are (lowercase, nothing internal, per "Writing the message"); and nothing about HTTP. No status codes in package `job`: the one place that turns errors into statuses belongs to the API.

## Working through it

A sensible order, each step with the check that says it is done. A panicking test stops the whole test binary, so `-run` is how you see one test at a time.

1. **`State.Terminal`, `New`, `ClaimOrder` and `Stats.Add`.** Small and independent. `go test -run 'TestNew|TestClaimOrder|TestStatsAdd|TestStateTerminal' ./internal/job/` passes. `ClaimOrder` is a comparison function for `slices.SortFunc`, returning negative, zero or positive ([generics in practice](/learn/go/errors-and-types/generics-in-practice) covers `cmp.Compare` and `cmp.Or`); the test shuffles six jobs ten times and sorts them.
2. **`Backoff`.** `go test -run TestBackoff ./internal/job/`. The test includes attempt 0 and attempt 1000 on purpose.
3. **The validators and `ValidationError.Error`.** `go test -run 'TestSpecValidate|TestValidateQueue|TestValidateRequestMembers' ./internal/job/`.
4. **`LeaseExpired`, `AttemptsLeft`, `Ready`.** `go test -run TestReady ./internal/job/`.
5. **The transitions.** `go test ./internal/job/` now runs everything. With `job.go` complete and `rules.go` still the starter's, the first five tests pass and `TestTransitions` stops at the backoff's `panic`; that is the dependency order above, made visible.
6. **`make lint`**, with `staticcheck.conf` still in place.

### Reading a failing check

Here is a `Fail` that passes every case but one. The test prints:

```text
--- FAIL: TestTransitions (0.00s)
    --- FAIL: TestTransitions/fail_with_attempts_left_backs_off (0.00s)
        job_test.go:243: job mismatch (-want +got):
              job.Job{
              	... // 8 identical fields
              	Priority:       1,
              	RunAt:          s"2026-03-01 12:00:12 +0000 UTC",
            - 	LeaseExpiresAt: s"0001-01-01 00:00:00 +0000 UTC",
            + 	LeaseExpiresAt: s"2026-03-01 12:01:00 +0000 UTC",
            - 	Worker:         "",
            + 	Worker:         "w1",
              	CreatedAt:      s"2026-03-01 12:00:00 +0000 UTC",
              	UpdatedAt:      s"2026-03-01 12:00:10 +0000 UTC",
              }
FAIL
```

Read it from the outside in. The subtest's name says which case: a fail with attempts left. The diff is `(-want +got)`, so the `-` lines are what the test expected and the `+` lines what the code produced: the job went back to `queued` with the right `RunAt` (12:00:10 plus a two-second backoff, since this was the second attempt), but it still has a worker and a lease. The zero `time.Time` prints as `0001-01-01 00:00:00 +0000 UTC`, which is how "no lease" looks in Go. Then find the rule in the specification, under `POST /v1/jobs/{id}/fail`:

```text repo:capstones/SPEC.md
With a live lease held by `worker`: `last_error = error`, `worker` and `lease_expires_at` cleared, and

- if `retry` is true and `attempt < max_attempts`: `state` `queued`,
  `run_at = now + backoff(attempt)`;
- otherwise `state` `dead` (`run_at` unchanged).
```

"Cleared" applies to both branches, and the code cleared them only on the way to `dead`. Left in, this one surfaces in milestone 2 far from its cause: run behind the reference's HTTP layer, the suite fails `test_retry_backs_off_exponentially` with "worker must be non-null exactly when the job is running", on a test about backoff. Here it took one line of diff.

## The traps

Each of these passes a casual test. Each was reproduced in a scratch copy of the reference with one deliberate change.

**Mutating before refusing.** `Fail` written in the natural reading order, recording the error first:

```text
--- FAIL: TestTransitions/fail_from_another_worker (0.00s)
    job_test.go:243: job mismatch (-want +got):
          job.Job{
          	... // 3 identical fields
          	Payload:     s`{"to":"ada@example.com"}`,
          	Result:      s"null",
        - 	LastError:   "",
        + 	LastError:   "x",
          	… 
        - 	UpdatedAt: s"2026-03-01 12:00:00 +0000 UTC",
        + 	UpdatedAt: s"2026-03-01 12:00:10 +0000 UTC",
          }
```

The error returned is the right one, `ErrLeaseLost`, which is what a casual test checks. Behind the reference's HTTP layer and in-memory store, as milestone 2 will run it, the suite catches the consequence: a worker that does not hold the lease sent `fail`, got its 409, and its error message was written into the job anyway.

```text
FAIL: test_only_the_lease_holder_may_act (m2_http.LeaseTest.test_only_the_lease_holder_may_act)
…
-  'last_error': 'boom',
+  'last_error': None,
…
   'worker': 'w1'} : refused requests change nothing
```

**The boundary of a lease.** The specification says a lease is live while `now < lease_expires_at`. The same rule written with `After`, as "expired when now is after the expiry", differs at exactly one instant:

```text
--- FAIL: TestReady/running_on_an_expired_lease (0.00s)
    job_test.go:92: Ready(2026-03-01 12:01:00 +0000 UTC) = false, want true
--- FAIL: TestTransitions/heartbeat_on_an_expired_lease (0.00s)
    job_test.go:236: error = <nil>, want the worker does not hold a live lease on the job
```

One instant sounds harmless, but every time in `jobq` is cut to the microsecond and `lease_expires_at` is exactly `updated_at + lease_seconds`, so the instant is reachable. From milestone 3 the same rule also exists in SQL (`lease_expires_at <= now` in the Postgres store's claim), and the two predicates must agree. Write it with `Before`, as the specification's `<` reads, in one method for "live" and its exact negation for "expired".

**The shift that wraps.** The one-line backoff:

```go
// naiveBackoff is the first version most people write: double the base once
// per attempt after the first, then cap.
func naiveBackoff(attempt int, base time.Duration) time.Duration {
	return min(base<<(attempt-1), maxBackoff*base)
}
```

The starter's test fails on it twice, once with a wrong answer and once with a crash:

```text
--- FAIL: TestBackoff (0.00s)
    job_test.go:268: Backoff(1000, 1s) = 0s, want 5m0s
panic: runtime error: negative shift amount [recovered, repanicked]
```

Attempt 0 shifts by -1, which panics at run time. Large attempts shift the bits out of the `int64` altogether. A program that prints both versions for a one-second base shows where it goes wrong:

```text
attempt    1: naive 1s                   capped 1s
attempt    9: naive 4m16s                capped 4m16s
attempt   10: naive 5m0s                 capped 5m0s
attempt   34: naive 5m0s                 capped 5m0s
attempt   35: naive -351909h41m29.709551616s capped 5m0s
attempt   36: naive -703819h22m59.419103232s capped 5m0s
attempt   63: naive 0s                   capped 5m0s
attempt 1000: naive 0s                   capped 5m0s
```

From attempt 35 the duration is negative, so `run_at` lands forty years in the past, and from attempt 56 (measured separately) every bit has been shifted out and it is zero. Either way the job is due at once, every time: a backoff that turns into a hot loop. Today `max_attempts` stops at 20, so the API cannot reach attempt 35. The function does not know that, and the cap of 20 is the kind of limit someone raises later without reading `Backoff`.

**A `ValidationError` that is a value.** Give `Error` a value receiver and return `ValidationError{…}` rather than `&ValidationError{…}`, and every message still reads right. The tests disagree, at every invalid case:

```text
--- FAIL: TestSpecValidate/bad_queue (0.00s)
    rules_test.go:70: {Queue:Emails …}.Validate(): got error queue: "Emails" is not a queue name: use 1 to 63 of a-z, 0-9, _ and -, starting with a letter or digit, want a *job.ValidationError for queue
```

`errors.AsType[*job.ValidationError]` looks for a pointer, and a `ValidationError` value is a different type. Run through the reference's HTTP layer, which builds its own "is required" errors as pointers, it gives two statuses for two flavours of the same mistake in one request body:

```text
$ curl -s -w ' %{http_code}\n' -H 'Content-Type: application/json' -d '{"limit":1,"lease_seconds":30}' http://127.0.0.1:18503/v1/queues/emails/claim
{"error":{"code":"invalid_request","message":"worker: is required"}}
 400
$ curl -s -w ' %{http_code}\n' -H 'Content-Type: application/json' -d '{"worker":"","limit":1,"lease_seconds":30}' http://127.0.0.1:18503/v1/queues/emails/claim
{"error":{"code":"internal","message":"internal error"}}
 500
```

Choose pointer or value for an error type once, write the receiver to match, and make every constructor return that form. The convention for struct error types is the pointer, as `*fs.PathError` and `*json.SyntaxError` are.

## Build it first. Then come back.

Stop here and write `internal/job`. Come back when `go test ./internal/job/` prints `ok` and `make lint` is quiet. The rest of this lesson reads the reference's version, and it teaches most when you have your own to compare.

## Reviewing against the reference

**One definition of a live lease.** Every transition that needs the lease asks one method, and every transition that ends one calls one helper:

```go repo:capstones/go/reference/internal/job/job.go
func (j *Job) heldBy(worker string, now time.Time) bool {
	return j.State == Running && j.Worker == worker && now.Before(j.LeaseExpiresAt)
}

func (j *Job) finish(s State, now time.Time) {
	j.State = s
	j.releaseLease()
	j.UpdatedAt = now
}

func (j *Job) releaseLease() {
	j.Worker = ""
	j.LeaseExpiresAt = time.Time{}
}
```

`heldBy` is the only place `now.Before(j.LeaseExpiresAt)` appears for "live", and `LeaseExpired` is its complement for "expired". `finish` is why `Complete`, `Expire`, `Cancel` and the dead branch of `Fail` cannot forget to release the lease; the retry branch of `Fail` calls `releaseLease` itself, which is exactly the call the failing check above was missing.

**Check, then mutate.** `Fail` reads top to bottom as the specification does:

```go repo:capstones/go/reference/internal/job/job.go
func (j *Job) Fail(worker, msg string, retry bool, base time.Duration, now time.Time) error {
	if !j.heldBy(worker, now) {
		return ErrLeaseLost
	}
	j.LastError = msg
	if !retry || !j.AttemptsLeft() {
		j.finish(Dead, now)
		return nil
	}
	j.State = Queued
	j.RunAt = now.Add(Backoff(j.Attempt, base))
	j.releaseLease()
	j.UpdatedAt = now
	return nil
}
```

The guard is the first statement, and everything after it may assume the lease. `Fail` does not validate `msg`: `ValidateFailure` does, and the API calls it first. Whether a domain method should re-check its arguments is a fair argument; the reference trusts its callers inside the module.

**A backoff that cannot overflow.**

```go repo:capstones/go/reference/internal/job/rules.go
func Backoff(attempt int, base time.Duration) time.Duration {
	// 2^9 > MaxBackoff, so the cap applies from the ninth doubling on, and
	// stopping the shift there keeps it far from overflowing.
	doublings := min(max(attempt, 1)-1, 9)
	return min(base<<doublings, MaxBackoff*base)
}
```

The insight is in the comment: once the doubling passes the cap there is no reason to keep doubling. `max(attempt, 1)` handles attempt 0 without a branch, and the built-in `min` and `max` (Go 1.21) keep it to two lines.

**Errors with their audience in mind.**

```go repo:capstones/go/reference/internal/job/rules.go
var (
	ErrNotFound            = errors.New("job not found")
	ErrNotCancellable      = errors.New("only a queued job can be cancelled")
	ErrLeaseLost           = errors.New("the worker does not hold a live lease on the job")
	ErrIdempotencyConflict = errors.New("the idempotency key was used with a different request")
)
```

The messages are sentences for an API client, which will read them in the `message` member. The stores add context with `%w` (the in-memory store returns `fmt.Errorf("%w: %s", job.ErrNotFound, id)`, the category-first form that errors are values allows for a sentinel naming a category), and `errors.Is` still finds the sentinel.

**Checking rather than parsing, and what parsing would cost.** `Spec.Validate` checks the payload with a look at its first byte:

```go repo:capstones/go/reference/internal/job/rules.go
	if s.Payload == nil {
		return invalid("payload", "is required")
	}
	// The API decodes the payload as a json.RawMessage, which is valid JSON
	// (possibly with leading space), so its first byte names its type.
	if p := bytes.TrimLeft(s.Payload, " \t\r\n"); len(p) == 0 || p[0] != '{' {
		return invalid("payload", "must be a JSON object")
	}
```

That is cheap and correct, but only because of a promise made elsewhere: the comment says the API decoded the payload as a `json.RawMessage`, which is always valid JSON. A competent engineer could choose parsing instead, and the Rust reference does: every limit is a type. In Go the queue name would look like this:

```go
// QueueName is a valid queue name. Outside its package, ParseQueueName (and
// decoding, which calls it) is the only way to get one that is not the zero
// QueueName.
type QueueName struct {
	name string
}

// ParseQueueName is the one place where text becomes a QueueName.
func ParseQueueName(s string) (QueueName, error) {
	if !queueName.MatchString(s) {
		return QueueName{}, fmt.Errorf("%q is not a queue name", s)
	}
	return QueueName{name: s}, nil
}
```

With an `UnmarshalText` that calls `ParseQueueName`, decoding refuses a bad name, and nothing downstream checks again. Decoding three bodies into a struct with a `QueueName` field:

```text
{"queue":"emails"}   "emails" <nil>
{"queue":"Emails"}   "" "Emails" is not a queue name
{}                   "" <nil>
```

The third line is the cost designing types warned about: the zero value escapes every constructor, so an absent member still produces a `QueueName`, and the boundary must check for the zero value anyway. The other costs are conversions: the Postgres store scans a `text` column into a `QueueName`, the path value arrives as a string, and the error no longer carries the field name the API needs unless the decoder supplies it. For a handful of limits and two stores, the reference judged the checks cheaper. For a domain where the same value crosses many packages (a tenant id, an amount of money), the type earns its keep.

### The same milestone in Rust

The Rust reference keeps the lease inside the state, so the invariant this lesson enforced with methods and tests is enforced by the compiler:

```rust repo:capstones/rust/reference/src/job.rs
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

A queued job with a worker cannot be constructed, and a `match` on `State` that forgets a variant does not compile. Its errors are one `thiserror` enum whose `LeaseLost` variant carries the job's id and the worker's name. What Go buys in return is a `Job` that a store can scan a row into field by field, and a state that is a string in every layer. [The Rust track's version of this milestone](/learn/rust/capstone/domain-and-errors) reviews the same decisions from the other side.

## Self-review checklist

- Every transition that can refuse checks before it assigns anything; a refused call leaves the job identical, field by field (`TestTransitions` compares whole jobs).
- "Live lease" is defined once, as `now < lease_expires_at`, and "expired" is its exact complement.
- Every path out of `running` clears `Worker` and `LeaseExpiresAt`, including a fail that retries.
- Claiming a job back from an expired lease sets `LastError` to `"lease expired"` and counts the attempt.
- `Backoff` is right at attempt 0, at the cap, and at attempts far beyond it, and never shifts by a negative or huge amount.
- Every validator returns a `*ValidationError` naming the member or header as the client spelled it, with a reason that reads after the name.
- Error messages are lowercase, add nothing internal, and make sense to an API client.
- Sentinels are matched with `errors.Is` and the validation type with `errors.AsType`, in your tests as well.
- Package `job` imports nothing of yours, nothing from `net/http`, and does not call `time.Now`.
- `Stats.Add` ignores a state it does not know rather than counting it somewhere.
- `make lint` is clean, and `go test ./internal/job/` passes with `-count=10`.

## Senior signals

- You put the domain's rules in one package with no I/O and make every adapter call them, so the rules exist once.
- You state the invariant a refused operation keeps (it changes nothing) and write the test that compares the whole value, not one field.
- You check the arithmetic at the edges of a formula (zero, the cap, overflow), not only the examples in the specification.
- You choose sentinel or type per error by what the caller must do with it, and keep transport concepts like status codes out of the domain.
- You can argue both sides of checking against parsing in Go, including the zero value that every constructor lets through.

## Check yourself

```quiz
- q: |-
    A pull request implements `Complete` like this. Which review comment matters most?

    ```go
    func (j *Job) Complete(worker string, result json.RawMessage, now time.Time) error {
    	j.Result = result
    	if !j.heldBy(worker, now) {
    		return ErrLeaseLost
    	}
    	j.finish("succeeded", now)
    	return nil
    }
    ```
  options: ["Use a value receiver so that the caller's job cannot be changed by mistake", "Assign `Result` after the check: a refused call has already overwritten the job", "Wrap `ErrLeaseLost` with the worker's name so the client can see who holds it", "Validate that `result` is a JSON object before storing it on the job"]
  answer: 1
  explanation: >-
    A worker that lost its lease gets ErrLeaseLost, but its stale result is already written into the job, and the in-memory store keeps changes made in place, so the next GET shows another worker's result on a running job. Check first, then mutate. Wrapping is fine but cosmetic; a value receiver would also discard the success path's changes; and the specification lets result be any JSON value.
- q: |-
    What does `naiveBackoff(35, time.Second)` return?

    ```go
    func naiveBackoff(attempt int, base time.Duration) time.Duration {
    	return min(base<<(attempt-1), maxBackoff*base)
    }
    ```
  options: ["`0s`, because every bit has been shifted out", "A negative duration, so the job is due again at once", "`5m0s`, because `min` applies the cap of 300 bases", "It panics, because the shift overflows an int64"]
  answer: 1
  explanation: >-
    One second is 1e9 nanoseconds; shifted left by 34 it no longer fits in an int64 and wraps to a negative number (measured: about -351,909 hours), and min of a negative and five minutes is the negative. run_at lands decades in the past. A shift never panics for a large count, only for a negative one (attempt 0), and the result becomes 0 only once every set bit has been shifted out, which for a one-second base was from attempt 56 on.
- q: |-
    `Ready` and `heldBy` are built on this `LeaseExpired`. Which `TestReady` case fails?

    ```go
    func (j *Job) LeaseExpired(now time.Time) bool {
    	return j.Running && now.After(j.LeaseExpiresAt)
    }
    ```
  options: ["None: `After` and `!Before` agree on every instant", "The job that expired on its last attempt: it is handed out again", "The running job one nanosecond before expiry: it is ready too early", "The running job exactly at its expiry instant: it is not ready yet"]
  answer: 3
  explanation: >-
    A lease is live while now < lease_expires_at, so at now == lease_expires_at it has expired and the job is ready. After is false at equality, so this Ready says false there, and Heartbeat built on the same predicate accepts a heartbeat it should refuse. Before the expiry both versions agree, and AttemptsLeft still guards the last attempt.
- q: |-
    `invalid` builds validation errors like this, and the HTTP layer maps errors with `errors.AsType[*ValidationError]`. What does a POST to `/v1/queues/Emails/jobs` get?

    ```go
    func (e ValidationError) Error() string { return e.Field + ": " + e.Reason }

    func invalid(field, reason string) error {
    	return ValidationError{Field: field, Reason: reason}
    }
    ```
  options: ["500 internal, because the value is not a `*ValidationError`", "It does not compile, because a value cannot implement `error`", "400 invalid_request, because the error's message names the field", "400 invalid_request, because `AsType` dereferences pointers for you"]
  answer: 0
  explanation: >-
    A ValidationError value and a *ValidationError are different types, and AsType looks for the pointer, so the mapping falls through to the default: 500 with a fixed message. It compiles: the method has a value receiver, so both the value and the pointer implement error. Pick one form for an error type and make every constructor return it.
- q: >-
    A teammate proposes giving each sentinel in package `job` an HTTP status (`ErrLeaseLost = &StatusError{409, "lease_lost", …}`) so that the API needs no mapping. What should the review say?
  options: ["Approve: a status on the error is the simplest way to keep the mapping consistent", "Keep HTTP out of the domain; map sentinels to statuses in one place in the API", "Move the sentinels into the API package, next to the handlers that return them", "Approve, but return the status from a method so that `errors.Is` still works"]
  answer: 1
  explanation: >-
    The job package is used by two stores and knows nothing about transport; a status code there couples the domain to HTTP and makes a second transport (a CLI, a gRPC API) inherit HTTP's codes. The API's writeError is the one place that chooses statuses, with errors.Is on the domain's sentinels. Moving the sentinels into the API would make the stores import the API, the wrong direction.
- q: |-
    `slices.SortFunc(jobs, byPriority)` sorts jobs whose priority is any `int`. What does a reviewer flag?

    ```go
    func byPriority(a, b Job) int {
    	return b.Priority - a.Priority
    }
    ```
  options: ["The subtraction can overflow; `cmp.Compare` cannot", "`SortFunc` needs a `less` function returning bool, not an int", "A comparison function must return only -1, 0 or 1", "It sorts lowest priority first; the arguments are the wrong way round"]
  answer: 0
  explanation: >-
    With unbounded ints, 1 minus math.MinInt overflows, and measured, a job of priority MinInt sorted ahead of priorities 1 and 0. cmp.Compare cannot overflow. In jobq the reference may subtract because priorities are validated to -100..100; the bound is what makes it safe, and it is worth a comment. Any negative, zero or positive value is a valid result for SortFunc.
```
