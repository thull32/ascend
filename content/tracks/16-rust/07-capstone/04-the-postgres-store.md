---
slug: the-postgres-store
title: "Milestone 3: the Postgres store, where concurrency stops being hypothetical"
description: Put jobq on Postgres with sqlx, keeping the state machine in Rust between a row lock and a save, claiming with FOR UPDATE SKIP LOCKED, making idempotency keys hold under concurrency, bounding every database operation, and proving both stores keep one contract, with each trap reproduced against the conformance suite.
minutes: 25
difficulty: hard
tags: [rust, capstone, postgres, sqlx, transactions, skip-locked, idempotency, cancellation, languages]
---
Until now `jobq` kept its jobs in a `HashMap` behind one mutex. Every operation ran alone, so "two workers claim at once" could not go wrong: the mutex made them take turns. Milestone 3 replaces that store with Postgres, and the turns disappear. Twelve claims arrive in the same millisecond on twelve pooled connections, each in its own transaction, and the database, not your mutex, decides who gets which row. A restart no longer loses anything, a hung database becomes something your server must survive, and an idempotency key now has to hold across processes.

The work is `migrations/0001_create_jobs.sql`, `PgStore` in `src/store/postgres.rs`, and `main` connecting and migrating before it listens (the starter's README lists it under "Milestone 3"). Nothing above the `Store` trait changes: the handlers you wrote in [the HTTP API](/learn/rust/capstone/the-http-api) are generic over it. Milestone 3 is checked by two things. The conformance suite's `m3_store.py`, with the server running:

```bash
make db          # Postgres 17 on 127.0.0.1:5440, from docker-compose.yml
make run         # in one terminal
make conformance M=m3
```

And a contract test suite of your own that runs the same tests against `MemoryStore` and `PgStore`. Against the reference it looks like this (all transcripts in this lesson come from scratch copies on a shared 32-thread Ryzen 9 9950X3D under WSL2, Rust 1.98.1, Postgres 17.11 in Docker; the server ran on another port and database, which the output does not depend on):

```text
test_claims_racing_to_drain_a_queue (m3_store.ConcurrentClaimTest.test_claims_racing_to_drain_a_queue) ... ok
test_concurrent_claims_never_share_and_never_wait (m3_store.ConcurrentClaimTest.test_concurrent_claims_never_share_and_never_wait) ... ok
test_one_key_different_bodies (m3_store.ConcurrentIdempotencyTest.test_one_key_different_bodies) ... ok
test_one_key_one_body (m3_store.ConcurrentIdempotencyTest.test_one_key_one_body) ... ok
test_a_hung_database_is_503_within_the_timeout (m3_store.DatabaseTimeoutTest.test_a_hung_database_is_503_within_the_timeout) ... ok
test_a_slow_query_within_the_timeout_succeeds (m3_store.DatabaseTimeoutTest.test_a_slow_query_within_the_timeout_succeeds) ... ok
test_jobs_and_keys_survive_a_restart (m3_store.RestartTest.test_jobs_and_keys_survive_a_restart) ... ok
test_a_slow_claim_does_not_hold_up_another (m3_store.SkipLockedTest.test_a_slow_claim_does_not_hold_up_another) ... ok

----------------------------------------------------------------------
Ran 8 tests in 11.575s

OK
```

The build usually takes 6 to 10 hours for someone who has done milestone 2; that is an estimate, and most of it goes into the claim and the tests, not the schema.

## The decisions this milestone forces

### Where does the state machine live: in SQL, or in Rust?

[Domain and errors](/learn/rust/capstone/domain-and-errors) put every transition in `job.rs` as a method that refuses an illegal move. With a database there is a tempting alternative: one conditional statement per transition, `UPDATE jobs SET ... WHERE id = $1 AND state = 'running' AND worker = $2 AND lease_expires_at > $3 RETURNING *`. One round trip and no lock held between statements. The cost is that the rules now exist twice, in Rust for the memory store and in SQL for Postgres, and they drift; and when the update touches no row you no longer know whether the job is missing (404) or held by someone else (409), so you query again. The other shape locks the row (`SELECT ... FOR UPDATE`), calls the same Rust method the memory store calls, and saves what it changed, in one transaction. It costs four round trips (`BEGIN`, select, update, `COMMIT`) and holds a row lock across two of them, which is cheap here because only one worker ever holds a job. [Make illegal states unrepresentable](/learn/rust/errors-and-types/make-illegal-states-unrepresentable) is the argument for keeping the rules in the types; here you pay for it in round trips.

### How does a claim avoid handing one job to two workers, without waiting?

A plain `SELECT` takes no lock, so two claims read the same rows. `FOR UPDATE` locks them, and the second claim queues behind the first. `FOR UPDATE SKIP LOCKED` locks what it can and passes over the rest; the PostgreSQL documentation ("The Locking Clause" in the `SELECT` reference) describes it as unsuitable for general work, since it gives "an inconsistent view of the data", but able "to avoid lock contention with multiple consumers accessing a queue-like table". That is this table. [MVCC and locking](/learn/databases/relational-fundamentals/mvcc-and-locking) measured the difference on a 400,000-job queue: sixteen workers with plain `FOR UPDATE` did the work of one.

### What happens when two enqueues bring the same key at the same moment?

The SPEC's answer is exact: of many simultaneous requests with one key and one body, one gets 201 and the rest 200 with the same job. "Look the key up, insert if it is free" is two statements with a gap between them, and every request in the gap inserts. The arbiter has to be a unique constraint on `(queue, idempotency_key)`, and the insert has to ask it: `INSERT ... ON CONFLICT (queue, idempotency_key) DO NOTHING RETURNING ...`. No row back means the key was taken; only then do you read the job that holds it and compare fingerprints. [Databases with sqlx and SeaORM](/learn/rust/services-in-rust/databases-with-sqlx-and-seaorm) measured the same race on enrolments: half the requests failed with check-then-insert, none with `ON CONFLICT`. [Idempotency and retries](/learn/system-design/building-blocks/idempotency-and-retries) has the design behind the key.

### What bounds each database operation, and what is left behind when the bound fires?

The SPEC asks for `JOBQ_DB_TIMEOUT_MS` on every operation, "including getting a connection", and 503 when it fires. There are three places to put it: the pool's `acquire_timeout`, Postgres's `statement_timeout`, and `tokio::time::timeout` around the whole operation. Only the last covers everything, including a database that stops answering mid-transaction, where `statement_timeout` never fires because Postgres never receives the bytes. A Tokio timeout cancels by dropping the future, wherever it is waiting ([tasks, cancellation and structured concurrency](/learn/rust/concurrency-and-async/tasks-cancellation-and-structured-concurrency), "Cancellation is drop"), so the real question is what a dropped operation leaves. With every write inside a `Transaction`, the answer is nothing: sqlx's `Transaction` documentation says that if neither `commit` nor `rollback` is called, "rollback is called on `drop`".

### `query!` or `query_as`?

The macros check each query against a live database at compile time; `query_as` with `#[derive(FromRow)]` checks at run time, and your tests have to run every query. The databases lesson sets out both; the next section shows what the macros cost on this particular code.

### How do you know the two stores agree?

`MemoryStore` is now the fake the API tests run against. If it drifts from `PgStore`, those tests pass and production does not. The fix is one contract: each behaviour written once as an `async fn` generic over `S: Store`, run for both stores, with the Postgres run skipped (loudly) when `DATABASE_URL` is unset. [Testing Rust services](/learn/rust/services-in-rust/testing-rust-services) argues for fakes over mocks; a contract test is what keeps a fake honest.

## Working through it

An order that keeps every step checkable:

1. **The schema.** Write the migration from the starter's comment: the fourteen members, the key and fingerprint, `UNIQUE (queue, idempotency_key)`, `CHECK`s that restate the state machine (a running job has a worker and a lease, a result only on success), and two partial indexes for the claim's two queries. Check: `psql` shows the table, and inserting a `running` row without a worker fails.
2. **Connect, migrate, ping.** `sqlx::migrate!("./migrations")` embeds the files at compile time and takes an advisory lock at run time. Check: the server starts twice in a row against the same database, and `/readyz` answers 200.
3. **`enqueue` and `get`.** Check: your contract tests for enqueue-then-get and idempotency pass for both stores; `m2_http` still passes against the Postgres server.
4. **The four transitions** (`cancel`, `heartbeat`, `complete`, `fail`) through one helper that locks, applies and saves. Check: a lifecycle contract test that applies each transition by hand to an expected `Job` and compares.
5. **The claim.** Check: `m3_store.ConcurrentClaimTest`, then `m3_store.SkipLockedTest`.
6. **Timeouts.** Check: `m3_store.DatabaseTimeoutTest`, then the whole file.

Run one test at a time from `conformance/` with the variables its README lists:

```bash
python3 -m unittest -v m3_store.SkipLockedTest
```

### Reading a failing check

The suite's messages are written to lead back to the SPEC. Here is the `SkipLockedTest` failure from the second trap below, trimmed of its traceback:

```text
FAIL: test_a_slow_claim_does_not_hold_up_another (m3_store.SkipLockedTest.test_a_slow_claim_does_not_hold_up_another)
AssertionError: 1.503867553001328 not less than 0.35 : a claim took 1.50s while another server's claim held rows: claims must skip rows another claim has locked (FOR UPDATE SKIP LOCKED), not wait for them
```

The numbers say what was measured: a claim on one server took 1.50 s, against a limit of 0.35 s. The test's comment in `m3_store.py` says how: two servers on one database, one of them behind a proxy that delays every reply from Postgres by 0.5 s, so its claim transaction holds its row locks for over a second. The sentence after the colon is the SPEC's "Concurrency" paragraph under `POST /v1/queues/{queue}/claim`: "a claim never waits for another claim's transaction". Message, test source, SPEC sentence: that is the path for every failure in the suite.

## The traps

Each of these passes a casual test: one curl, one worker, one request at a time. Each was reproduced by changing one thing in a scratch copy of the reference and running the suite against it.

### A claim that reads without locking

Both of the claim's `SELECT`s, without `FOR UPDATE SKIP LOCKED`. The concurrent-claim tests fail, though not the way you might expect:

```text
AssertionError: round 0, claimer 1: POST /v1/queues/t-580ta79r0ekl/claim answered 503, want 200. Body: {"error":{"code":"unavailable","message":"the database did not answer in time"}}
```

and the server's log, at level error:

```text
"error":"internal error: error returned from database: deadlock detected at line 1130: deadlock detected at line 1130"
```

Two claims read the same rows, then each saved them with one `UPDATE ... FROM UNNEST(...)`, which locks rows in whatever order the join visits them. Two transactions locking overlapping rows in different orders wait for each other until Postgres's deadlock detector kills one (500), while the claims queued behind them run out of time (503). With one job per claim there is nothing to deadlock on, and the failure is the quiet one. A script releasing twelve single-job claims at once, five rounds, against the reference and then the broken copy:

```text
12 claimers x 5 rounds, limit 1: statuses {200: 60}
60 distinct jobs handed out, 0 of them to more than one worker
12 claimers x 5 rounds, limit 1: statuses {200: 60}
10 distinct jobs handed out, 8 of them to more than one worker
  job 01a26fab-0f07-7744-ba01-03b8bade7bf0 -> w5, w2, w11, w1, w9, w6, w3, w4, w8
```

Every request answered 200, and one job went to nine workers. Under `READ COMMITTED` the second `UPDATE` waits for the first to commit, finds its `WHERE jobs.id = v.id` still true, and overwrites it. Nine workers now run the same email.

### `FOR UPDATE` without `SKIP LOCKED`

This one is correct: in two runs of the script with five jobs per claim, 300 jobs went out and none twice, and both concurrent-claim tests passed. It fails only `SkipLockedTest`, the failure read above. A claim that waits for another inherits that one's latency, so one slow transaction (a slow network, a busy database) stalls every worker on the queue. Nothing in the results gives it away. The `SELECT` reference notes that locked rows "will not be returned if they were updated after the snapshot and no longer satisfy the query conditions", but Postgres reads on past them to fill the `LIMIT`, so a claim that waited still came back full. Only the clock shows the wait, which is why the reference's contract tests leave it to `SkipLockedTest`.

### Check, then insert

`enqueue` written as "select the key; if absent, insert", with no `ON CONFLICT`. Sixteen simultaneous requests with one key and one body:

```text
AssertionError: Lists differ: [200, 200, 200, 201, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500] != [200, 200, 200, 200, 200, 200, 200, 200, 200, 200, 200, 200, 200, 200, 200, 201]
```

Three requests arrived after the winner committed and got their 200; twelve were in the gap, inserted, and hit the constraint:

```text
"error":"internal error: error returned from database: duplicate key value violates unique constraint \"jobs_queue_idempotency_key_key\" at line 666: …"
```

The constraint kept the data right, so the duplicate job never existed. What broke is the contract: a client that retried an enqueue because its connection dropped got a 500 for doing the right thing.

### A transaction held across an `.await` that can be cancelled

The transaction helper with a slow call between the save and the commit, the shape of "notify another service while we hold the row":

```rust fragment
tokio::time::sleep(Duration::from_secs(3)).await;
```

With `JOBQ_DB_TIMEOUT_MS=1000`, a script claims a job, heartbeats it, and watches `pg_stat_activity` from the database's side:

```text
00.880 claimed 01a26fab-d0f0-7495-8d9e-a40eb2e3132b: lease_expires_at 2026-12-13T13:52:00.862982Z
00.894 heartbeat sent
01.396 during the heartbeat, sessions idle in a transaction:
    idle in transaction|Client|
        UPDATE jobs SET state = v.state, result = v.result, las
01.902 heartbeat answered 503 after 1.002032s: {"error":{"code":"unavailable","message":"the database did not answer in time"}}
01.905 right after, sessions idle in a transaction:
02.061 job now: lease_expires_at 2026-12-13T13:52:00.862982Z
02.075 a second worker's complete: 409 after 0.002438s
```

For a second, one session sat `idle in transaction` holding the job's row lock. Then the timeout dropped the future, the `Transaction` inside it was dropped uncommitted, and sqlx rolled it back: no session left in a transaction, the lease exactly as the claim set it, and the next request on that row answered in 2 ms instead of queuing for a lock. That is the property you want from cancellation by drop. An operation is either committed or it never happened, whichever `.await` it was dropped at, so a timeout or a client hanging up cannot leave half a heartbeat behind. What it cannot undo is the slow call itself, if that call had effects: an email sent inside a transaction that rolls back is still sent. Keep anything that is not the database outside `begin` and `commit`.

## Build it first. Then come back.

Stop here until `make conformance M=m3` passes and your contract tests run against both stores. Then read on and compare.

## Reviewing against the reference

### Lock, apply in Rust, save

```rust repo:capstones/rust/reference/src/store/postgres.rs
    async fn update(
        &self,
        id: JobId,
        transition: impl FnOnce(&mut Job, OffsetDateTime) -> Result<(), Error> + Send,
    ) -> Result<Job, Error> {
        self.timed(async {
            let mut tx = self.pool.begin().await.map_err(db)?;
            let row: Option<JobRow> = sqlx::query_as(LOCK_ONE)
                .bind(id.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?;
            let mut job = Job::try_from(row.ok_or(Error::NotFound(id))?)?;
            // A refused transition returns here; dropping `tx` rolls back.
            transition(&mut job, now())?;
            save(&mut tx, [&job]).await?;
            tx.commit().await.map_err(db)?;
            Ok(job)
        })
        .await
    }
```

Four transitions are one line each (`self.update(id, Job::cancel)`). A refused transition is a `?` that drops `tx`, so "refused" and "rolled back" are the same code path. `NotFound` and `LeaseLost` come out naturally distinct, which the conditional-`UPDATE` design has to reconstruct. The bound `+ Send` on the closure is there because the trait promises `Send` futures ([async traits and lifetimes](/learn/rust/concurrency-and-async/async-traits-and-lifetimes)).

### The claim: lock what is free, save it in one statement

```rust repo:capstones/rust/reference/src/store/postgres.rs
const LOCK_READY: &str = concat!(
    "SELECT ",
    job_columns!(),
    " FROM jobs
     WHERE queue = $1
       AND (   (state = 'queued' AND run_at <= $2)
            OR (state = 'running' AND lease_expires_at <= $2 AND attempt < max_attempts))
     ORDER BY priority DESC, run_at, created_at, id
     LIMIT $3
     FOR UPDATE SKIP LOCKED"
);
```

The rows come back to Rust, `Job::claim` and `Job::expire` change them, and `save` writes them all with one `UPDATE jobs ... FROM UNNEST($1::uuid[], $2::text[], ...)`: one array per column, one round trip however many jobs. The deadlock in the first trap cannot happen here, because the `SELECT` already holds every row the `UPDATE` touches and no other claim can hold any of them.

This is the choice a competent engineer could make differently. The single statement in [MVCC and locking](/learn/databases/relational-fundamentals/mvcc-and-locking), `UPDATE jobs SET ... WHERE id IN (SELECT id ... FOR UPDATE SKIP LOCKED) RETURNING *`, claims in one round trip and holds its locks for no time at all (the SKIP LOCKED test's comment says it passes too). It would cost the claim rules, written a second time in SQL, including the "lease expired" `last_error` and the burial of expired last attempts in a separate statement. The reference pays two extra round trips per claim to keep one state machine. Under the load test in milestone 5 that is the trade worth measuring.

### Idempotency: the constraint decides

```rust repo:capstones/rust/reference/src/store/postgres.rs
const INSERT: &str = concat!(
    "INSERT INTO jobs (id, queue, state, payload, attempt, max_attempts, priority, \
                       run_at, created_at, updated_at, idempotency_key, fingerprint)
     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
     ON CONFLICT (queue, idempotency_key) DO NOTHING
     RETURNING ",
    job_columns!()
);
```

A job without a key binds `NULL`, and `NULL`s never collide in a unique constraint, so one statement serves both cases. When the insert returns no row, a second query fetches the holder and compares the SHA-256 fingerprints. Notice what the insert does when a concurrent request has inserted the same key but not yet committed: it waits for that transaction to finish, then does nothing. That wait is what turns sixteen racing requests into one 201 and fifteen 200s.

### Three timeouts, one of which you cannot remove

```rust repo:capstones/rust/reference/src/store/postgres.rs
    async fn timed<T>(&self, op: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
        tokio::time::timeout(self.config.timeout, op)
            .await
            .map_err(|elapsed| Error::Unavailable(Box::new(elapsed)))?
    }
```

`connect` also sets the pool's `acquire_timeout` and passes `statement_timeout` to every session, so that Postgres abandons work nobody is waiting for; `db()` maps `PoolTimedOut` and Postgres's `query_canceled` (`57014`) to `Unavailable`, which `api/error.rs` turns into 503. Here is something the suite cannot tell you. With the Tokio timeout deleted, `DatabaseTimeoutTest` still passed. sqlx's `test_before_acquire` defaults to true, so every checkout pings the connection, and the pool documentation counts that ping inside `acquire_timeout`: the hung database was caught while being pinged. Turn the ping off as well and the same test fails:

```text
  test_a_hung_database_is_503_within_the_timeout (m3_store.DatabaseTimeoutTest.test_a_hung_database_is_503_within_the_timeout) [GET a job] ... ERROR
  test_a_hung_database_is_503_within_the_timeout (m3_store.DatabaseTimeoutTest.test_a_hung_database_is_503_within_the_timeout) [enqueue] ... ERROR
TimeoutError: timed out
```

Each request hung until the suite's own 15-second client gave up. The outer timeout is the only one that covers a query already on the wire. Keep it, and remember the ping: milestone 5's profile comes back to it.

### Queries checked at run time

```rust repo:capstones/rust/reference/src/store/postgres.rs
//! Queries are checked at run time (`sqlx::query_as`, not `query_as!`), so
//! the crate builds without a database; `tests/store.rs` runs every query
//! against a real one.
```

To see what the alternative costs here, the `get` query was rewritten as `query_as!` in a scratch copy. With the reference's constant:

```text
error: expected string literal
   --> src/store/postgres.rs:240:39
    |
240 |             let row: Option<JobRow> = sqlx::query_as!(JobRow, SELECT_ONE, id.as_uuid())
    |                                       ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
```

The macros take a literal, so the shared column list built with `concat!` has to be written out in each of the six queries that read a job. With the SQL inline and no database, the build stops with ``set `DATABASE_URL` to use query macros online, or run `cargo sqlx prepare` to update the query cache``. With the database, it found a real mismatch: `payload` is `jsonb`, which the macro maps to `serde_json::Value`, and `JobRow` wants `Json<Payload>`:

```text
error[E0277]: the trait bound `sqlx::types::Json<serde_json::Map<std::string::String, JsonValue>>: From<JsonValue>` is not satisfied
```

That is fixed with a column override (`payload AS "payload: Json<Payload>"`) in every query that reads it. For nine statements in one file, all exercised by tests that run in under a second, the reference judged the cache and the overrides not worth it. With fifty queries and a team changing the schema weekly, the macros would earn their keep.

### One contract, two stores

```rust repo:capstones/rust/reference/tests/store.rs
contract!(memory, async { Some(MemoryStore::new(BACKOFF)) });
contract!(postgres, postgres());
```

The macro turns each generic test into one `#[tokio::test(flavor = "multi_thread", worker_threads = 4)]` per store, since concurrent claims need real parallelism to mean anything. With `DATABASE_URL` set:

```text
running 18 tests
test memory::claim_order ... ok
…
test postgres::concurrent_idempotency ... ok
test postgres::lease_expiry ... ok
test postgres::concurrent_claims ... ok

test result: ok. 18 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.87s
```

### The same milestone in Go

The [Go track's milestone 3](/learn/go/capstone/the-postgres-store) makes the same decisions: lock, apply the transition in Go, save; `SKIP LOCKED`; `ON CONFLICT DO NOTHING`; the same schema. The visible differences are in cancellation and in how the claim saves. Go wraps each operation in `context.WithTimeout` and runs it inside `pgx.BeginFunc`, which rolls back when the function returns an error, including the context's; Rust drops the future and lets `Transaction`'s destructor do it. And Go saves a claim's jobs as a batch of single-row updates, pipelined in one round trip, rather than one `UNNEST` statement:

```go repo:capstones/go/reference/internal/pgstore/pgstore.go
		batch := &pgx.Batch{}
		for i := range expired {
			expired[i].Expire(now)
			queueSave(batch, expired[i])
		}
		for i := range claimed {
			claimed[i].Claim(worker, lease, now)
			queueSave(batch, claimed[i])
		}
```

## Self-review checklist

- Every write is inside a transaction, and nothing but database calls happens between `begin` and `commit`.
- The claim's two queries say `FOR UPDATE SKIP LOCKED`, and the claim runs in one transaction (SPEC, claim "Concurrency").
- Idempotency is decided by a unique constraint and `ON CONFLICT`, never by a prior `SELECT`.
- The memory store and the Postgres store call the same transition methods from `job.rs`.
- Every store method goes through one timeout that wraps the whole operation, acquire included (SPEC, "Timeouts").
- A timeout and a pool timeout are 503 `unavailable` with fixed text; nothing from sqlx reaches a response body.
- The schema's `CHECK`s restate the state machine, so a store bug fails loudly instead of writing a running job without a worker.
- Migrations run before the listener binds, and starting twice changes nothing (SPEC, "Start-up").
- Whatever a 201 promised is committed before the response (m3's restart test uses SIGKILL).
- One reading of the clock per operation, cut to microseconds, so `lease_expires_at == updated_at + lease_seconds` holds exactly.
- Contract tests run every behaviour against both stores, and the Postgres run says when it skipped.
- `make conformance M=m3` passes ten times in a row, not once.

## Senior signals

- You can say what happens to a half-done operation at every `.await` in your store, and you put the boundary of "half-done" in a transaction so that the answer is "nothing".
- You know `SKIP LOCKED` trades a consistent view for no waiting, and why a queue is the one table where that trade is right.
- You let a unique constraint arbitrate races and treat any check-then-act on shared rows as a bug until shown otherwise.
- You know which of your timeouts covers which phase (acquire, ping, statement, the whole operation) and do not trust a green test to tell you.
- You keep business rules in one language and pay for it in round trips knowingly, with a number from a load test rather than a guess.
- You keep in-memory fakes honest with a contract suite that runs against the real dependency.

## Check yourself

```quiz
- q: |-
    A learner's claim reads ready jobs with this query, then saves them with one `UPDATE ... FROM UNNEST(...)` in the same transaction. What does `m3_store.ConcurrentClaimTest` report?

    ```sql
    SELECT * FROM jobs
    WHERE queue = $1 AND state = 'queued' AND run_at <= $2
    ORDER BY priority DESC, run_at, created_at, id
    LIMIT $3
    ```
  options: ["Nothing: the claim runs in a transaction, which isolates it", "Only slower claims, since the updates wait for each other", "500s and 503s from deadlocks between overlapping updates", "A syntax error, because `LIMIT` needs a locking clause"]
  answer: 2
  explanation: >-
    A plain SELECT takes no row locks, and READ COMMITTED does not stop two transactions reading the same rows. Both claims then update overlapping rows in different orders and deadlock: Postgres kills one (a 500) and the claims queued behind run out of time (503). With one job per claim there is no deadlock and the quieter failure shows: the second UPDATE waits, re-checks its WHERE, overwrites, and two workers are told they hold one job.
- q: >-
    A learner's claim uses FOR UPDATE without SKIP LOCKED. Both of the suite's concurrent-claim tests pass. Which m3 test fails, and why?
  options: ["`SkipLockedTest`, because one slow claim stalls the others", "`RestartTest`, because the row locks survive a restart", "None of them, because plain FOR UPDATE meets the spec", "`ConcurrentIdempotencyTest`, because key inserts now wait on claims"]
  answer: 0
  explanation: >-
    Plain FOR UPDATE is correct, but a claim that meets a locked row waits for the other transaction to end. The concurrent tests' claims last milliseconds, and Postgres fills each batch past the rows it waited on, so the results look right. SkipLockedTest makes one server's claim hold its locks for over a second through a slow proxy and measures claims on the other server: they took 1.5 s. The spec says a claim never waits for another claim's transaction. Locks do not survive a restart, and enqueue never touches the rows a claim locks.
- q: |-
    `enqueue` is written as two statements, both on the pool:

    ```sql
    SELECT id, fingerprint FROM jobs WHERE queue = $1 AND idempotency_key = $2;
    -- if no row:
    INSERT INTO jobs (...) VALUES (...) RETURNING *;
    ```

    Sixteen identical requests with one key arrive together. What do clients see?
  options: ["One 201, a few 200s, and the rest 500 from unique violations", "One 201 and fifteen 200s, because the unique constraint arbitrates", "Sixteen 201s and sixteen jobs, because nothing stops the inserts", "One 201 and fifteen 409s, because the fingerprints are compared"]
  answer: 0
  explanation: >-
    Requests that run their SELECT after the winner commits find the key and return 200. Those whose SELECT falls in the gap all insert, and the unique constraint rejects them with an error the store reports as internal, so 500. The constraint keeps the data right, but the contract (exactly one 201, the rest 200) breaks. INSERT ... ON CONFLICT DO NOTHING moves the arbitration into one statement. The bodies are identical, so there is no conflict to report.
- q: >-
    In the reference, a heartbeat's future is dropped by the store's timeout after `save` has run and before `commit`. What does a GET of the job show afterwards?
  options: ["The extended lease, once the pool reuses the connection", "The old lease, because the dropped transaction rolls back", "A 503 until the row lock times out on the database", "The extended lease, since the update was already sent"]
  answer: 1
  explanation: >-
    The update ran inside the transaction, and an uncommitted transaction's changes are visible to nobody else. Dropping the future drops the sqlx Transaction, whose destructor rolls it back. Measured, the session left the idle-in-transaction state at once, the lease read exactly as the claim had set it, and another request on the row answered in 2 ms, so no lock was left behind. Only a commit that reached the server before the drop would persist the change.
- q: >-
    A reviewer deletes the `tokio::time::timeout` from the reference's `timed` and the whole m3 suite still passes, including the hung-database test. What explains it?
  options: ["`statement_timeout` fires on the server, which answers with an error", "The suite's proxy closes connections after the timeout it reads", "sqlx pings each connection on acquire, inside `acquire_timeout`", "axum applies a default request timeout of a few seconds"]
  answer: 2
  explanation: >-
    sqlx's test_before_acquire defaults to true, and the pool documentation counts the ping inside acquire_timeout. The suite pauses the database while the server is idle, so the next request hangs in the ping and acquire_timeout turns it into a 503. With the ping turned off as well, GET and enqueue hung until the suite's client gave up. statement_timeout cannot fire when the server never receives the query, the proxy only holds bytes, and axum sets no request timeout.
- q: >-
    A teammate proposes replacing lock, apply and save with one statement per transition, for example `UPDATE jobs SET ... WHERE id = $1 AND worker = $2 AND lease_expires_at > $3 RETURNING *`. Which review comment matters most?
  options: ["It writes the rules twice, and a missing row no longer tells 404 from 409", "It cannot be bounded by the store's timeout, since it is one statement", "It fails under concurrency, because the UPDATE takes no row lock", "It needs `SERIALIZABLE` isolation to be correct, which costs retries"]
  answer: 0
  explanation: >-
    A conditional UPDATE is atomic and takes its own row lock, so it is correct at READ COMMITTED and is easily timed out. Its costs are design costs: the transition rules exist in SQL for Postgres and in Rust for the memory store, and can drift; and zero rows updated could mean no such job or a lease someone else holds, so a second query is needed for the spec's 404 versus 409. It saves round trips, which is the trade to weigh with a load test.
```
