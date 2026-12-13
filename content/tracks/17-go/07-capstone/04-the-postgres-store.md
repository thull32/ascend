---
slug: the-postgres-store
title: "Milestone 3: the Postgres store, where two workers race for one row"
description: The jobq store on pgxpool, transactions that lock a row and apply the domain's transition, claims with FOR UPDATE SKIP LOCKED, idempotency keys that hold under concurrency, a deadline on every query, and one contract test run against both stores, with each trap reproduced against the conformance suite.
minutes: 25
difficulty: hard
tags: [go, golang, capstone, postgres, pgx, transactions, skip-locked, idempotency, context, race-detector]
---
Milestone 2 ended with every endpoint answering correctly on a map behind a mutex. Milestone 3 keeps the HTTP layer exactly as it is and replaces the store underneath it with Postgres. The `api.Store` interface you wrote against is the seam: if the API needs a change to accept the new store, the seam was in the wrong place.

This is the milestone where the hard part stops being visible in a single process. The mutex in `memstore` made every claim atomic for free. In Postgres, two claims arrive on two connections, inside two transactions, and nothing in Go orders them: the database's row locks do, or nothing does. Every trap below passes milestone 2's suite, and one of them passes the store's own concurrent tests as well.

It is checked by two things. The store contract, `storetest.Run`, which both stores' tests call, run with the race detector:

```bash
JOBQ_TEST_DATABASE_URL=postgres://jobq:jobq@127.0.0.1:5440/jobq make test
```

and the conformance suite's milestone 3, against the server `make run` started:

```bash
make conformance M=m3
```

The starter begins where you would expect, at the first thing the store's test touches:

```text
$ JOBQ_TEST_DATABASE_URL=… go test ./internal/pgstore/
--- FAIL: TestStore (0.00s)
panic: TODO(milestone 3): a table of applied migrations, and an advisory lock so that servers starting together take turns [recovered, repanicked]
…
example.com/jobq/migrations.Apply(...)
	/…/starter/migrations/migrations.go:21
```

The reference passes all eight m3 tests in about ten seconds (9.5 s here: Go 1.27.5, pgx 5.13.0, Postgres 17.11 in Docker, on a 32-thread Ryzen 9 9950X3D under WSL2). Expect the build to take **six to ten hours** if milestone 2 is solid; that is an estimate, and most of it goes into the claim and into making the contract test fail for the right reasons.

## The decisions this milestone forces

### Where do the rules live: in SQL, or in package `job`?

You can write each transition as one statement: `UPDATE jobs SET state = 'succeeded', … WHERE id = $1 AND state = 'running' AND worker = $2 AND lease_expires_at > $3`, and read "no row updated" as `lease_lost` (or `not_found`; you need a second query to tell them apart). One round trip, no row lock held across Go code. The cost is that the state machine now exists twice: once in package `job`, tested in milestone 1, and once in SQL `WHERE` clauses, tested only through the suite.

The alternative is to lock the row with `SELECT … FOR UPDATE`, load it into a `job.Job`, call the same method milestone 1 tested, and write the row back, in one transaction. Two or three round trips, and the rules live in one place. The memory store already calls those methods under its mutex; the Postgres store calls them under a row lock. [Databases in Go](/learn/go/services-in-go/databases-with-database-sql-pgx-and-sqlc) has the transaction shape (begin, deferred rollback, commit) and the warning that matters here: hold a transaction only around database work, never around a network call.

### What locks a claimed row, and what does a second claim do when it meets that lock?

A claim reads ready jobs and then writes them. Without a lock between the read and the write, two transactions read the same rows and both write them. With `FOR UPDATE`, the second waits for the first. With `FOR UPDATE SKIP LOCKED`, the second passes over the locked rows and takes the next ones. The PostgreSQL documentation's section on the locking clause of `SELECT` says skipping locked rows "provides an inconsistent view of the data", unsuitable for general work, but usable "to avoid lock contention with multiple consumers accessing a queue-like table", which is this table. The spec's claim section makes it a rule: a claim never waits for another claim's transaction. [MVCC and locking](/learn/databases/relational-fundamentals/mvcc-and-locking) measured what the difference costs: 390 jobs a second with sixteen workers on `FOR UPDATE`, 5,807 with `SKIP LOCKED`.

### What happens when two requests with one idempotency key arrive at once?

Reading the key and inserting if it is absent is the obvious code, and it is a race: both requests read "absent". The database must decide, through a unique index on `(queue, idempotency_key)`. Then the question is what the loser does. It can catch the unique violation (SQLSTATE `23505`) and read the winner's row; or it can insert with `ON CONFLICT (queue, idempotency_key) DO NOTHING RETURNING …`, get no row back, and read the winner's row. Either way it must then compare fingerprints, because "same key, different body" is a 409, not a 200.

### Whose clock, and how many readings?

The spec lets `now` come from the server or from Postgres's `now()`, provided one operation reads it once. Reading it in Go, cut to microseconds, makes both stores return identical times and lets the contract test compare a stored job with what the rules predict, to the microsecond. Reading it in SQL means the transitions need the database's time passed back in. Decide before you write the first query.

### What bounds each query, and what does the client see when the bound is hit?

`JOBQ_DB_TIMEOUT_MS` bounds every operation, waiting for a connection included, and its expiry is a 503 `unavailable`. That is two jobs. A `context.WithTimeout` around each store method makes the query give up; the error must then reach `writeError` still recognisable as `context.DeadlineExceeded`, which means wrapping with `%w` at every layer. [Context and cancellation](/learn/go/concurrency/context-and-cancellation) covers both halves: deadlines only shrink, so the store's timeout cannot outlive the request's; and a context error is returned wrapped, so callers can still test it with `errors.Is`. Dialing has a setting of its own in pgx (`ConnConfig.ConnectTimeout`); set it from the same variable, so that a connection the pool opens outside any request is bounded too.

### How do you know the two stores agree?

The API's tests run on `memstore`. If `memstore` and `pgstore` disagree about anything (claim order, a refused transition, what a cancelled job's `worker` is), those tests are testing a fiction. The answer is one contract, written once, run against both: `storetest.Run(t, store, backoff)`. [Testing with dependencies](/learn/go/testing-and-tooling/testing-with-dependencies) makes the case for fakes over mocks and for testing storage against a real Postgres; this is both at once, and the fake is held to the real thing.

## Working through it

1. **The schema and `migrations.Apply`.** One migration file, embedded with `go:embed`, a `schema_migrations` table, and a transaction-scoped advisory lock so two servers starting together take turns. Put the invariants in `CHECK` constraints (a running job has a worker and a lease; only a succeeded job has a result) so that a bug in the store is refused by the database instead of written. Done when starting the server twice leaves one row in `schema_migrations` and `\d jobs` shows your constraints and the two partial indexes the claim needs.
2. **The contract, before the store.** Move what your milestone 2 handler tests assumed about the store into `storetest`: enqueue and get, idempotency, cancel, claim order, lease expiry, a lifecycle, and the two concurrent tests (claims, and one idempotency key from sixteen goroutines). Done when it passes on `memstore` under `-race`.
3. **The store, one method at a time.** `Enqueue` and `Get`; then one helper that locks a row, applies a transition and saves it, which gives you `Cancel`, `Heartbeat`, `Complete` and `Fail`; then `Claim`; then `Stats` and `Ping`. Done when `storetest` passes against Postgres with `-race`, several runs in a row (`-count=5`).
4. **Wire `main`.** Parse `DATABASE_URL` into a `pgxpool.Config`, set the connect timeout, migrate, then listen. Done when m2 passes against the Postgres-backed server: the contract did not change.
5. **Milestone 3's suite.** Done when `make conformance M=m3` is green, ten runs in a row.

### Reading a failing check

Here is what the suite printed for one of the traps below:

```text
FAIL: test_a_slow_claim_does_not_hold_up_another (m3_store.SkipLockedTest.test_a_slow_claim_does_not_hold_up_another)
…
AssertionError: 1.4817744430001767 not less than 0.35 : a claim took 1.48s while another server's claim held rows: claims must skip rows another claim has locked (FOR UPDATE SKIP LOCKED), not wait for them
```

Read it from the outside in. The test's class names the behaviour (`SkipLockedTest`); its comment in `m3_store.py` says how it is staged: two servers on one database, the slow one behind the suite's TCP proxy, which delays every reply from Postgres by half a second, so its claim transaction holds its row locks for a second or more while the fast server claims all along. The number is the worst latency the fast server saw (1.48 s) against a bound of 0.7 × 0.5 s. The sentence points at the spec's claim section, paragraph "Concurrency": a claim never waits for another claim's transaction. Every m3 failure message names a rule this way; find the rule before you touch the code.

## The traps

Each trap below is one deliberate change to a copy of the reference, built and run against the store contract and the suite. Every one of the five copies passed milestone 2's 52 tests.

### A claim that reads without locking

```text
$ diff -u reference/internal/pgstore/pgstore.go trap-nolock/internal/pgstore/pgstore.go
…
@@ -177,8 +177,7 @@
 			  AND (   (state = 'queued' AND run_at <= $2)
 			       OR (state = 'running' AND lease_expires_at <= $2 AND attempt < max_attempts))
 			ORDER BY priority DESC, run_at, created_at, id
-			LIMIT $3
-			FOR UPDATE SKIP LOCKED`,
+			LIMIT $3`,
 			queue, now, limit)
```

```text
$ go test -race ./internal/pgstore/
--- FAIL: TestStore (0.02s)
    --- FAIL: TestStore/ConcurrentClaims (0.73s)
        storetest.go:318: round 0: job 01a26ff9-e0b9-7602-909d-e2184eb81250 was handed out twice
        storetest.go:318: round 0: job 01a26ff9-e0de-7d0f-bab1-841c8494d462 was handed out twice
…
$ python3 -m unittest -v m3_store.ConcurrentClaimTest
…
AssertionError: 652 != 150 : no job is handed out twice
…
AssertionError: round 0: job 01a26ff9-eaf4-762a-9ab7-c2b1d7a3fce9 was handed to w0 and to w1: two claims must never return the same job
```

Ten claimers draining 150 jobs handed out 652 (624 on an earlier run: the number varies, never the verdict). Trace it at READ COMMITTED with two claims, A and B, limit 2, jobs j1 to j4 queued:

| Step | A | B |
|---|---|---|
| 1 | `SELECT` reads j1, j2 (no lock) | `SELECT` reads j1, j2 (no lock) |
| 2 | `UPDATE j1, j2`: takes their row locks | `UPDATE j1`: waits for A's lock |
| 3 | `COMMIT` | wakes; `WHERE id = $1` still matches; overwrites j1, then j2 |
| 4 | returns j1, j2 to worker A | returns j1, j2 to worker B |

The `UPDATE` did lock, and B did wait, but B had already decided which rows to take. The lock has to be taken by the read that chooses.

### `FOR UPDATE` without `SKIP LOCKED`

The same line, with `FOR UPDATE` alone. This one passes the store contract and the suite's concurrent-claim tests, four runs out of four:

```text
$ go test -race ./internal/pgstore/
ok  	example.com/jobq/internal/pgstore	1.741s
$ python3 -m unittest -v m3_store.ConcurrentClaimTest m3_store.SkipLockedTest
test_claims_racing_to_drain_a_queue (…) ... ok
test_concurrent_claims_never_share_and_never_wait (…) ... ok
test_a_slow_claim_does_not_hold_up_another (…) ... FAIL
```

with the failure quoted in the previous section. Postgres explains why the counts come out right. Its documentation of the locking clause says rows that matched as of the snapshot are locked but "will not be returned if they were updated after the snapshot and no longer satisfy the query conditions", and that with a `LIMIT`, "locking stops once enough rows have been returned to satisfy the limit". So B waits on j1, finds it running when A commits, drops it, and moves on down the order until it has its two. Correct jobs, serialised claims: every claim waits for the one before it, which on a healthy database lasts a millisecond and on a slow one lasts as long as the slowest transaction. Only a test that measures waiting can see it, which is why `SkipLockedTest` exists, and why the comment on `storetest`'s concurrent-claims test says it can see only what results show (no job shared, no claim short while enough are ready) and names `SkipLockedTest` as the check for waiting.

### Check, then insert

```text
$ diff -u reference/internal/pgstore/pgstore.go trap-checkinsert/internal/pgstore/pgstore.go
…
+	if key != nil {
+		var fingerprint []byte
+		existing, err := scan(s.pool.QueryRow(ctx,
+			`SELECT `+columns+`, fingerprint FROM jobs WHERE queue = $1 AND idempotency_key = $2`,
+			spec.Queue, spec.IdempotencyKey), &fingerprint)
+		if err == nil {
…
+	}
 	rows, _ := s.pool.Query(ctx, `
 		INSERT INTO jobs (`+columns+`, idempotency_key, fingerprint)
 		VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
-		ON CONFLICT (queue, idempotency_key) DO NOTHING
 		RETURNING `+columns,
…
```

Sequential tests pass: the second request finds the first's row. Sixteen at once do not:

```text
$ python3 -m unittest -v m3_store.ConcurrentIdempotencyTest
…
AssertionError: Lists differ: [201, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500] != [200, 200, 200, 200, 200, 200, 200, 200, 200, 200, 200, 200, 200, 200, 200, 201]
```

and the server's log has fifteen of these, one per loser:

```text
{"time":"…","level":"ERROR","msg":"request failed","status":500,"error":"inserting a job: ERROR: duplicate key value violates unique constraint \"jobs_queue_idempotency_key_key\" (SQLSTATE 23505)","request_id":"18e356d1-…"}
```

The unique index did its job: no duplicate job exists. The code did not handle the index saying no. Across five runs of both tests, nine of ten failed, on two separate days; each time the exception was the very first run against a cold pool, where opening connections spread the requests out. A race that hides on a cold start is the kind a manual test never sees.

### A deadline that never becomes a 503

Two variants. In the first, `Get` keeps its timeout but wraps with `%v` instead of `%w`:

```text
AssertionError: GET a job while the database hangs, with JOBQ_DB_TIMEOUT_MS=500: GET /v1/jobs/01a26ffa-b658-7086-9df9-936873f42d83 answered 500, want 503. Body: {"error":{"code":"internal","message":"internal error"}}
```

The query gave up after 500 ms as it should, but `errors.Is(err, context.DeadlineExceeded)` in `writeError` saw only text. In the second, `Get` drops its `context.WithTimeout` and relies on the request's context, which has no deadline:

```text
  File "/…/capstones/conformance/harness.py", line 97, in request
    r = conn.getresponse()
…
TimeoutError: timed out
----------------------------------------------------------------------
Ran 1 test in 16.922s
```

The request hung until the suite's own 15-second client timeout gave up on it. In production nobody gives up for you: the handler holds its pool connection, the next requests wait for connections, and one hung replica of Postgres becomes a full outage.

## What `-race` adds here, and what it cannot

The reference's whole test suite, the Postgres store's included, runs clean under `go test -race`. The race detector finds unsynchronised access to Go memory, and the first trap contains none: every goroutine touches only its own variables, and the race is between two Postgres transactions. That is why it ran green on the race detector's side and red on the contract's.

Where it does help is the memory store. A copy whose `Claim` releases its mutex after choosing the ready jobs and claims them outside it (lock to read, write outside: the same shape as the first trap) fails the contract without `-race`, and with it the detector names both lines:

```text
WARNING: DATA RACE
Write at 0x00c0003d2020 by goroutine 93:
  example.com/jobq/internal/job.(*Job).Claim()
      /…/internal/job/job.go:109 +0x244
  example.com/jobq/internal/memstore.(*Store).Claim()
      /…/internal/memstore/memstore.go:107 +0xaf7
…
Previous read at 0x00c0003d2020 by goroutine 89:
  example.com/jobq/internal/memstore.(*Store).Claim.func1()
      /…/internal/memstore/memstore.go:105 +0xce
```

Which earlier read it pairs with the write varies from run to run (the sort's comparison here; on other runs `LeaseExpired` in the scan): the detector reports the conflict it happened to see first.

So both checks are needed: `-race` for the Go side of the seam, concurrent contract tests for the database side. [Sharing memory safely](/learn/go/concurrency/sharing-memory-safely) explains the mechanism: the detector sees only accesses that actually happened in Go code, ordered by Go's synchronisation.

## Build it first. Then come back.

Stop here until `make test` (with `JOBQ_TEST_DATABASE_URL` set) and `make conformance M=m3` are green on your code. The rest of this lesson reads the reference's choices, and it is worth more once you have made your own.

## Reviewing against the reference

**One helper owns the transaction and the row lock.** Every single-job transition goes through `update`, which is the whole of the "rules in Go" decision:

```go repo:capstones/go/reference/internal/pgstore/pgstore.go
// update applies a transition to job id under a row lock. Only one worker
// holds a job, so the lock is never contended for long.
func (s *Store) update(ctx context.Context, id uuid.UUID, transition func(*job.Job, time.Time) error) (job.Job, error) {
	ctx, cancel := context.WithTimeout(ctx, s.timeout)
	defer cancel()
	var j job.Job
	err := pgx.BeginFunc(ctx, s.pool, func(tx pgx.Tx) error {
		rows, _ := tx.Query(ctx, `SELECT `+columns+` FROM jobs WHERE id = $1 FOR UPDATE`, id)
		var err error
		j, err = pgx.CollectExactlyOneRow(rows, scanJob)
		if errors.Is(err, pgx.ErrNoRows) {
			return notFound(id)
		}
		if err != nil {
			return fmt.Errorf("locking job %s: %w", id, err)
		}
		if err := transition(&j, now()); err != nil {
			return err // nothing to write: the transition refused
		}
		return save(ctx, tx, j)
	})
	if err != nil {
		return job.Job{}, err
	}
	return j, nil
}
```

`pgx.BeginFunc` commits when the function returns nil and rolls back otherwise, so a refused transition (`ErrLeaseLost`) rolls back a transaction that wrote nothing, and the sentinel comes out unwrapped for `writeError`. Plain `FOR UPDATE` is right here, unlike in the claim: a second request for the same job should wait its turn and then see the new state. The ignored error in `rows, _ := tx.Query(…)` will draw a review comment from anyone used to `database/sql`; pgx's documentation for `Query` says it is allowed to ignore that error and handle it in the `Rows`, and `CollectExactlyOneRow` returns it.

**The claim locks with the read that chooses.**

```go repo:capstones/go/reference/internal/pgstore/pgstore.go
rows, _ = tx.Query(ctx, `
	SELECT `+columns+` FROM jobs
	WHERE queue = $1
	  AND (   (state = 'queued' AND run_at <= $2)
	       OR (state = 'running' AND lease_expires_at <= $2 AND attempt < max_attempts))
	ORDER BY priority DESC, run_at, created_at, id
	LIMIT $3
	FOR UPDATE SKIP LOCKED`,
	queue, now, limit)
```

The jobs are then claimed with `job.Job.Claim` in Go and saved with one `pgx.Batch`, a single round trip for up to a hundred `UPDATE`s. A competent engineer could write the whole claim as one statement instead, `UPDATE jobs SET … WHERE id IN (SELECT id … FOR UPDATE SKIP LOCKED) RETURNING …`: one round trip, locks held for the length of one statement (the suite's comment notes that this passes `SkipLockedTest` too). What it costs is the claim's rules (attempt plus one, `last_error` on a taken-back lease, the lease's expiry) written again in SQL, outside the tests of milestone 1. The reference pays two extra round trips to keep one state machine; at a few thousand claims a second that is the right trade, and at a hundred thousand it might not be.

**Idempotency is decided by the index, and the loser reads the winner.**

```go repo:capstones/go/reference/internal/pgstore/pgstore.go
// With a key already taken, the insert does nothing (after waiting for
// a concurrent insert of the key to commit or roll back) and returns no
// row: the job is then the one holding the key.
rows, _ := s.pool.Query(ctx, `
	INSERT INTO jobs (`+columns+`, idempotency_key, fingerprint)
	VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
	ON CONFLICT (queue, idempotency_key) DO NOTHING
	RETURNING `+columns,
	append(values(&j), key, spec.Fingerprint)...)
inserted, err := pgx.CollectRows(rows, scanJob)
if err != nil {
	return job.Job{}, false, fmt.Errorf("inserting a job: %w", invalidJSON(err))
}
if len(inserted) == 1 {
	return inserted[0], true, nil
}
```

The comment carries the mechanism: a second insert of a key that an uncommitted transaction holds waits for that transaction to finish, so by the time `DO NOTHING` returns no row, the winner's row is committed and the following `SELECT` sees it. Jobs without a key pass `NULL`, and the migration's comment notes that NULLs are distinct, so they never collide. Catching `23505` would work as well; `ON CONFLICT` keeps the error path for real errors.

**Every operation has a deadline, and the deadline keeps its type.** Each method opens with `context.WithTimeout(ctx, s.timeout)`, the server sets pgx's dial timeout from the same variable, and the one place errors become statuses tests for the type:

```go repo:capstones/go/reference/internal/api/respond.go
case errors.Is(err, context.DeadlineExceeded):
	status, code, message = http.StatusServiceUnavailable, "unavailable", "the database did not answer in time; retry later"
```

```go repo:capstones/go/reference/cmd/jobq/main.go
c.db.ConnConfig.ConnectTimeout = c.dbTimeout
```

**Migrations take turns through an advisory lock.**

```go repo:capstones/go/reference/migrations/migrations.go
return pgx.BeginFunc(ctx, pool, func(tx pgx.Tx) error {
	if _, err := tx.Exec(ctx, "SELECT pg_advisory_xact_lock($1)", lockID); err != nil {
		return fmt.Errorf("taking the migration lock: %w", err)
	}
```

A transaction-scoped lock is released by the commit or rollback, so a server that dies mid-migration cannot leave it held. Running migrations from the server at start-up is the spec's requirement; [Databases in Go](/learn/go/services-in-go/databases-with-database-sql-pgx-and-sqlc) argues that a fleet should migrate once, as a deploy step, and that is what you would change for ten replicas.

### The same milestone in Rust

The [Rust track's version of this milestone](/learn/rust/capstone/the-postgres-store) makes the same structural choices (lock, apply the transition from `job.rs`, save; `SKIP LOCKED`; `ON CONFLICT DO NOTHING`) with sqlx. The contrast worth reading is the timeout. Where the Go reference relies on the context to abandon a query from the client side, the Rust reference also tells Postgres to stop:

```rust repo:capstones/rust/reference/src/store/postgres.rs
pub async fn connect(options: PgConnectOptions, config: PgStoreConfig) -> Result<Self, Error> {
    // The client gives up on a query after `timeout`; the server should
    // too, rather than finish work nobody is waiting for.
    let options = options.options([("statement_timeout", config.timeout.as_millis())]);
```

A cancelled context makes pgx abandon the connection (its default `DeadlineContextWatcherHandler` sets a deadline on the socket and sends Postgres nothing), so a query still running on the server carries on until it finishes or next writes to the dead socket; `statement_timeout` stops it there too. Adding the same to the Go reference is one line in `pgxpool.Config` (`ConnConfig.RuntimeParams`), and a good item for your milestone note.

## Self-review checklist

- Every store method derives a context with the store's timeout before its first query, and `Ping` too.
- Every error from pgx is wrapped with `%w` and a phrase saying what the store was doing; no `%v` anywhere on that path.
- A refused transition writes nothing and returns the sentinel `errors.Is` can match.
- The claim's ready query carries `FOR UPDATE SKIP LOCKED`; single-job updates carry `FOR UPDATE`.
- Expired leases with no attempts left are buried in the same transaction as the claim.
- Enqueue with a key either inserts or reads the existing row; a `23505` never reaches the client.
- The schema has a unique index on `(queue, idempotency_key)` and `CHECK`s for every invariant of package `job`.
- Each operation reads the clock once, at microsecond precision.
- Migrations are embedded, recorded, and serialised by an advisory lock; starting twice changes nothing.
- `storetest.Run` runs against both stores, including concurrent claims and concurrent enqueues with one key, and passes under `-race` five times in a row.
- No transaction spans anything but database work.
- `make conformance M=m3` passes ten times in a row.

## Senior signals

- You put the lock on the read that chooses the rows, and can explain from a two-transaction trace why locking only on the `UPDATE` hands one job to two workers.
- You distinguish "never share" from "never wait", and know that only a latency test separates `FOR UPDATE` from `FOR UPDATE SKIP LOCKED`.
- You make the database the arbiter of uniqueness and design the loser's path, rather than checking first and hoping.
- You treat a timeout as two obligations: the query must stop, and the error must keep its identity until the one place that turns it into a 503.
- You hold the fake to the real store with one contract test, and know that `-race` checks Go's memory while that contract checks the database's.
- You can say what the rules-in-Go design costs in round trips and when a single-statement claim would earn its duplicated rules.

## Check yourself

```quiz
- q: |-
    Four claim implementations run inside one transaction at READ COMMITTED. Which passes both `ConcurrentClaimTest` and `SkipLockedTest`?

    ```sql
    -- A
    SELECT … WHERE <ready> ORDER BY … LIMIT $3;            -- then UPDATE each id
    -- B
    SELECT … WHERE <ready> ORDER BY … LIMIT $3 FOR UPDATE; -- then UPDATE each id
    -- C
    SELECT … WHERE <ready> ORDER BY … LIMIT $3 FOR UPDATE SKIP LOCKED; -- then UPDATE
    -- D
    UPDATE jobs SET … WHERE <ready> RETURNING …;           -- no LIMIT, one statement
    ```
  options: ["A, because the UPDATE takes the row locks anyway", "D, because a single statement cannot race with itself", "B, because waiting for the lock prevents sharing", "C, because locked rows are passed over, not waited for"]
  answer: 3
  explanation: >-
    A lets two transactions choose the same rows before either locks them; measured, 150 jobs were handed out 624 and 652 times in two runs. B never shares and returns full counts (locking continues past rows that stopped matching until the limit is met), but each claim waits for the one before it, which SkipLockedTest measures. D ignores the limit, so a claim of 5 takes every ready job on the queue. Only C chooses and locks in one step without waiting.
- q: |-
    A store implements idempotency keys like this, with a unique index on `(queue, idempotency_key)`. What does the suite's `test_one_key_one_body` (sixteen simultaneous identical requests) report?

    ```sql
    SELECT … FROM jobs WHERE queue = $1 AND idempotency_key = $2;
    -- if no row:
    INSERT INTO jobs (…) VALUES (…) RETURNING …;
    ```
  options: ["One 201 and mostly 500s, from the unique violation", "One 201 and fifteen 200s, since the index prevents duplicates", "A deadlock error from Postgres on most of the requests", "Sixteen 201s and sixteen jobs, since the SELECT found nothing"]
  answer: 0
  explanation: >-
    Every request reads "absent" before any insert commits, so all of them insert. The unique index refuses all but one with SQLSTATE 23505, which the store returns as an ordinary error and the API maps to 500; measured, one 201, at most a few 200s from requests that arrived after the commit, and the rest 500. The index kept the data correct; the code did not handle its refusal. ON CONFLICT DO NOTHING (or catching 23505) and reading the winner's row turns those into 200s.
- q: |-
    A pull request changes one line in the Postgres store's `Get`. Which review comment matters?

    ```text
    -		return job.Job{}, fmt.Errorf("reading job %s: %w", id, err)
    +		return job.Job{}, fmt.Errorf("reading job %s: %v", id, err)
    ```
  options: ["None: the message text is identical, so the client sees the same error", "The timeout no longer fires, because %v evaluates the context early", "It leaks the database error text to the client in the 500's message", "A hung database now answers 500 instead of 503, because DeadlineExceeded is lost"]
  answer: 3
  explanation: >-
    The query still gives up after JOBQ_DB_TIMEOUT_MS, but with %v the error chain is cut, so errors.Is(err, context.DeadlineExceeded) in writeError is false and the response is the generic 500; the suite reports "answered 500, want 503". The message to the client is fixed text either way, and the timeout itself is unaffected.
- q: >-
    A store's tests pass under `go test -race` against Postgres, yet the suite reports a job handed to two workers. What follows?
  options: ["The detector only samples, so the run should be repeated with -count", "The duplicate is a flaky suite artefact, since -race found nothing", "The race is between database transactions, which -race cannot see", "The race detector was not enabled for the test's goroutines"]
  answer: 2
  explanation: >-
    The race detector instruments Go memory accesses and Go synchronisation. Two claims that each read rows in their own transaction and then update them share no Go memory: the conflict is in Postgres, ordered (or not) by row locks. Only a concurrent test of the store's behaviour, like storetest's ConcurrentClaims or the suite's, can catch it. Applied to the in-memory store, the same shape of mistake is a Go data race, and -race names both lines.
- q: |-
    A reviewer new to pgx flags the ignored error in this code from the reference. What is the right response?

    ```text
    rows, _ := tx.Query(ctx, `SELECT … FROM jobs WHERE id = $1 FOR UPDATE`, id)
    j, err = pgx.CollectExactlyOneRow(rows, scanJob)
    ```
  options: ["Agree: the error is lost, so a broken connection reads as no rows", "Agree: a failed Query leaves rows nil and the collect call panics", "Explain: Query cannot fail inside a transaction once Begin has succeeded", "Explain: pgx delivers Query's error through Rows, and collecting returns it"]
  answer: 3
  explanation: >-
    pgx documents that it is safe to read from the returned Rows even if Query returned an error, that the error is then available from the Rows, and that ignoring Query's error to handle it in Rows is allowed. CollectExactlyOneRow closes the rows and returns that error, so nothing is lost. With database/sql the same shape would be a bug, which is why the comment is reasonable from someone used to it.
```
