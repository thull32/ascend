---
slug: databases-with-sqlx-and-seaorm
title: "Databases with sqlx and SeaORM: pools, transactions and the queries you actually send"
description: Use Postgres from async Rust the way production teams do, with a pool sized against max_connections, bound and compile-time checked queries in sqlx, transactions that roll back when dropped, single-statement upserts, no N+1, append-only migrations and tests against a real database, reading this app's SeaORM code as the worked example.
minutes: 55
difficulty: hard
tags: [rust, sqlx, sea-orm, postgres, transactions, migrations, services, languages]
---
A SQLAlchemy repository function, the kind every Python service has:

```python
def order_history(session, email):
    orders = session.execute(
        text(f"SELECT o.id, o.total_cents FROM orders o JOIN customers c ON c.id = o.customer_id "
             f"WHERE c.email = '{email}' ORDER BY o.id")
    ).all()
    return [(o, session.execute(text("SELECT sku, quantity FROM order_lines WHERE order_id = :id"),
                                {"id": o.id}).all()) for o in orders]
```

Ported to sqlx 0.9, the f-string does not compile:

```text
error[E0277]: dynamic SQL strings should be audited for possible injections
   --> examples/fmtsql.rs:5:39
    |
  5 |     let (n,): (i64,) = sqlx::query_as(&sql).fetch_one(pool).await?;
    |                        -------------- ^^^^ dynamic SQL string
    |                        |
    |                        required by a bound introduced by this call
    |
    = help: the trait `SqlSafeStr` is not implemented for `&std::string::String`
    = note: prefer literal SQL strings with bind parameters or `QueryBuilder` to add dynamic data to a query.

            To bypass this error, manually audit for potential injection vulnerabilities and wrap with `AssertSqlSafe()`.
            For details, see the docs for `SqlSafeStr`.
(the note on `&'static str` and the location in sqlx's source are cut)
```

sqlx 0.9 accepts only `&'static str` as SQL unless you wrap a string in `AssertSqlSafe`. The first-month fix is to do exactly that, since the message says how:

```rust
pub async fn order_history(pool: &PgPool, email: &str) -> sqlx::Result<Vec<(Order, Vec<Line>)>> {
    let sql = format!(
        "SELECT o.id, o.total_cents FROM orders o JOIN customers c ON c.id = o.customer_id \
         WHERE c.email = '{email}' ORDER BY o.id"
    );
    let orders: Vec<Order> = sqlx::query_as(AssertSqlSafe(sql)).fetch_all(pool).await?;
    let mut history = Vec::new();
    for order in orders {
        let lines: Vec<Line> =
            sqlx::query_as("SELECT sku, quantity FROM order_lines WHERE order_id = $1 ORDER BY id")
                .bind(order.id)
                .fetch_all(pool)
                .await?;
        history.push((order, lines));
    }
    Ok(history)
}
```

Against a local Postgres 17 with two customers, one of whom has 200 orders of three lines:

```text
grace@example.com: 1 orders, 3 lines
nobody@example.com' OR '1'='1: 201 orders, 603 lines
```

1. **The assertion was false.** `AssertSqlSafe` is a promise that someone audited the string, and a customer-supplied email is not audited. The second call returned every order in the database.
2. **1 + N round trips.** Ada's 200 orders cost 201 queries. Measured below, that is 270 ms for a page that needs 2 ms.
3. **Outside a transaction, each of the 201 statements sees its own snapshot** (and may run on a different pooled connection): a line added halfway through appears in one order and not in another. Consistency across statements needs a transaction, which is a later section.

The idiom: values are always bound, and the lines for all the orders come back in one statement.

```rust
pub async fn order_history(pool: &PgPool, email: &str) -> sqlx::Result<Vec<(Order, Vec<Line>)>> {
    let orders: Vec<Order> = sqlx::query_as(
        "SELECT o.id, o.total_cents FROM orders o JOIN customers c ON c.id = o.customer_id \
         WHERE c.email = $1 ORDER BY o.id",
    )
    .bind(email)
    .fetch_all(pool)
    .await?;
    let ids: Vec<i64> = orders.iter().map(|o| o.id).collect();
    let lines: Vec<Line> = sqlx::query_as(
        "SELECT order_id, sku, quantity FROM order_lines WHERE order_id = ANY($1) ORDER BY order_id, id",
    )
    .bind(&ids)
    .fetch_all(pool)
    .await?;
    let mut by_order: HashMap<i64, Vec<Line>> = HashMap::new();
    for line in lines {
        by_order.entry(line.order_id).or_default().push(line);
    }
    Ok(orders
        .into_iter()
        .map(|o| {
            let lines = by_order.remove(&o.id).unwrap_or_default();
            (o, lines)
        })
        .collect())
}
```

```text
grace@example.com: 1 orders, 3 lines
nobody@example.com' OR '1'='1: 0 orders, 0 lines
```

A bound `$1` travels to Postgres separately from the SQL text, in the extended protocol's Bind message, so no value can change what the statement means. `= ANY($1)` with a `Vec<i64>` bound as a Postgres array turns N lookups into one. The rest of this lesson is what sits under those two functions: the pool, the query APIs, transactions, the ORM this repository uses, migrations and tests.

## The pool

`PgPool` (sqlx) and `DatabaseConnection` (SeaORM, which wraps sqlx's pool) are handles. sqlx's `Pool` documentation says cloning it "is cheap as it is simply a reference-counted handle to the inner pool state", which is why this app's `AppState` holds a `DatabaseConnection` and every service holds a clone of it ([axum and tower](/learn/rust/services-in-rust/axum-and-tower) measured what such clones cost). A query on `&pool` checks a connection out, runs, and returns it.

A connection is one Postgres backend process speaking one protocol conversation, so **it runs one statement at a time**. Rust makes that structural: executing on a connection takes `&mut`, so two tasks cannot share one without a lock, and concurrency comes from holding several. A request that holds a checked-out connection holds one of a fixed number of slots, which is what makes the next decision the important one.

### Sizing it against `max_connections`

The language-neutral arithmetic (Little's law, the budget across processes) is in [connection management](/learn/databases/storage-and-scale/connection-management). This app's version of it is three lines of deployment configuration in `.railway/railway.ts`:

```typescript repo:.railway/railway.ts
      // Up to 2 replicas, and up to 4 while a deploy overlaps old and new:
      // 4 x 15 = 60 of Postgres's 100 connections, leaving room for
      // migrations and psql. Boot warns if the headroom drops below 10.
      DATABASE_POOL_MAX: "15",
```

and the pool options that consume it, in `crates/api/src/state.rs`:

```rust repo:crates/api/src/state.rs
        .max_connections(config.database_pool_max)
        .min_connections(2)
        // SeaORM passes this to sqlx as the acquire timeout: how long a
        // request waits for a free connection before failing fast.
        .acquire_timeout(Duration::from_secs(5))
        .idle_timeout(Duration::from_secs(300))
        // Recycle connections so server-side memory and plan caches reset
        // and failovers are picked up.
        .max_lifetime(Duration::from_secs(30 * 60))
        // Ping only connections idle for a while, not every checkout: saves
        // a round trip per request while still catching dead sockets.
        .test_before_acquire_if_idle_for(Duration::from_secs(60))
```

The overlap is the part people forget: during a rolling deploy the old replicas still hold their pools while the new ones open theirs, so the budget is twice the replica count. `check_connection_budget` in the same file runs at boot, reads `max_connections` and the number of backends in `pg_stat_activity`, and logs a warning when this replica's pool would leave fewer than ten. It warns rather than refuses, so a replica still starts during an incident. sqlx's own defaults are worth knowing because they are what you get without a decision: `max_connections` 10, `acquire_timeout` 30 seconds, `test_before_acquire` on (a round trip per checkout, which this app narrows to connections idle for a minute).

### What a starved pool looks like

Two connections, a 500 ms acquire timeout, and two requests that each hold a connection across a slow call to another service:

```rust
async fn slow_request(pool: PgPool, name: &str, started: Instant) {
    let result = async {
        let mut conn = pool.acquire().await?;
        sqlx::query("SELECT 1").execute(&mut *conn).await?;
        tokio::time::sleep(Duration::from_millis(1500)).await; // the slow call
        sqlx::query("SELECT 1").execute(&mut *conn).await?;
        Ok::<_, sqlx::Error>(())
    }
    .await;
```

```text
fast C    after   603 ms: Err(PoolTimedOut)
slow A    after  1509 ms: Ok(())
slow B    after  1553 ms: Ok(())
```

Request C needed the database for one millisecond and failed after waiting 500, while the database itself was idle. That is what pool exhaustion looks like in production: the database's CPU is low, latency climbs to the acquire timeout, and the errors are `PoolTimedOut` (in SeaORM, `DbErr::ConnectionAcquire`). This app maps that to a 500; [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary) argues it should be a 503 with `Retry-After`. The fix is rarely a bigger pool. It is not holding a connection across an `.await` that does not need the database: run the slow call first, or between two short checkouts. Acquiring through `&pool` per query does that automatically; an explicit `acquire()`, a transaction, or a SeaORM `DatabaseTransaction` kept alive across an HTTP call does not. In async Rust the mistake is invisible in the types, because a `PoolConnection` is `Send` and lives happily across any `.await`.

## sqlx: SQL you write, checked when you can

sqlx's README puts its position in a heading, "SQLx is not an ORM!": you write SQL, and the crate binds parameters, maps rows to types and, optionally, checks the SQL against a real database at compile time.

### Compile-time checked queries

`query!` and `query_as!` connect to the database named by `DATABASE_URL` (or found in a `.env` file in the directory or any parent) *while compiling*, ask Postgres to prepare the statement, and generate code from what it reports: the parameter types, the column names and types, and whether each column can be null. Without a database, the build stops:

```rust fragment
use sqlx::PgPool;

pub async fn order_total(pool: &PgPool, id: i64) -> sqlx::Result<i64> {
    let row = sqlx::query!("SELECT total_cents FROM orders WHERE id = $1", id)
        .fetch_one(pool)
        .await?;
    Ok(row.total_cents)
}
```

```text
error: set `DATABASE_URL` to use query macros online, or run `cargo sqlx prepare` to update the query cache
 --> examples/m1.rs:4:15
  |
4 |     let row = sqlx::query!("SELECT total_cents FROM orders WHERE id = $1", id)
  |               ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
```

(This block and the next are the only ones in the lesson that this course's checker does not compile, because what they do depends on which database the build can reach; their outputs are from real builds, without a database and then with the lesson's.) With `DATABASE_URL` pointing at the lesson's database, the same function compiles, and the two mistakes that a Python test suite finds at run time become build errors (both outputs are from that build):

```rust fragment
use sqlx::PgPool;

pub async fn largest_order(pool: &PgPool, customer: i64) -> sqlx::Result<i64> {
    let row = sqlx::query!(
        "SELECT max(total_cents) AS largest FROM orders WHERE customer_id = $1",
        customer
    )
    .fetch_one(pool)
    .await?;
    Ok(row.largest)
}
```

```text
error[E0308]: mismatched types
  --> examples/m3.rs:10:8
   |
10 |     Ok(row.largest)
   |     -- ^^^^^^^^^^^ expected `i64`, found `Option<i64>`
   |     |
   |     arguments to this enum variant are incorrect
(the help text is cut)
```

`max` over no rows is `NULL`, Postgres says so, and the macro made the field `Option<i64>`: the customer with no orders is a compile error instead of a decode panic. A misspelt column fails the same way, with Postgres's own message: `error returned from database: column "totl_cents" does not exist`.

A build that needs a running database is a problem for CI and for anyone without one, so the macros have an offline mode. The `query!` documentation, under "Offline Mode": run `cargo sqlx prepare` (from `sqlx-cli`) with the database up, commit the generated `.sqlx` directory, and build without `DATABASE_URL`; `cargo sqlx prepare --check` in CI fails when a query changed and the cache was not regenerated. The cost is a step every developer must remember, and a schema that the cache, not the database, describes.

### `query_as` and `FromRow`: the same mapping, checked by tests

The functions in this lesson use `sqlx::query_as` (no `!`) with `#[derive(sqlx::FromRow)]` structs. Nothing is checked at build time: a wrong column name is a run-time `ColumnNotFound`, a nullable column read into `i64` a run-time decode error. In exchange, no database is needed to compile, the SQL can be built at run time (with `QueryBuilder`, which binds as it goes, not `format!`), and the struct is a type you name and reuse. Teams that choose the macros usually still use `query_as` for the handful of dynamic queries; teams that do not choose them make up the difference with integration tests against a real database.

The method decides how many rows you expect, and the documentation's table for `query!` applies to every query type: `execute` for statements without rows (`rows_affected()` on the result), `fetch_one` for exactly one (an error, `RowNotFound`, if there are none), `fetch_optional` for zero or one (`Option`), `fetch_all` for a `Vec`, and `fetch` for a `Stream` that decodes rows as they arrive, which is how you export a million rows without holding them in memory. Picking `fetch_one` where the row may legitimately be missing turns a 404 into a 500.

### Binding is not optional

The opening's injection is the oldest bug in database code, and sqlx 0.9 made the safe path the default: a SQL argument must be a `&'static str` (a literal, which cannot contain request data) unless you assert otherwise. Values go through `.bind()`. Identifiers (a column to sort by, a table name) cannot be bound in Postgres, so dynamic ordering maps a request value through a `match` to one of a fixed set of literals, as the admin user list does in `crates/core/src/services/admin.rs`:

```rust repo:crates/core/src/services/admin.rs
impl UserSort {
    /// Fixed fragments, never user input.
    fn order_by(self) -> &'static str {
        match self {
            UserSort::Newest => "u.created_at DESC",
            UserSort::Oldest => "u.created_at ASC",
            UserSort::LastActive => "last_active DESC NULLS LAST, u.created_at DESC",
            UserSort::Lessons => "lessons_completed DESC, u.created_at DESC",
            UserSort::Email => "u.email ASC",
        }
    }
}
```

`UserSort` is a serde enum, so an unknown sort value is rejected when the query string is parsed, before any SQL exists. This app has the binding rule without sqlx's type: its raw SQL goes through SeaORM's `Statement::from_sql_and_values`, and the `format!` calls you will find build SQL only from constants, as in `crates/core/src/services/activity.rs`:

```rust repo:crates/core/src/services/activity.rs
pub async fn record<C: ConnectionTrait>(db: &C, user_id: Uuid) -> AppResult<()> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "INSERT INTO activity_days (user_id, day) SELECT u.id, {LOCAL_TODAY} FROM users u WHERE u.id = $1 \
             ON CONFLICT (user_id, day) DO NOTHING"
        ),
        [user_id.into()],
    ))
    .await?;
    Ok(())
}
```

`LOCAL_TODAY` is a `const &str` of SQL; the user id is bound as `$1`. A reviewer checks every `format!` near SQL for exactly that split.

## Transactions: commit, or drop and roll back

```rust
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE accounts SET balance_cents = balance_cents - $2 WHERE id = $1")
        .bind(from)
        .bind(cents)
        .execute(&mut *tx)
        .await?;
    let credited =
        sqlx::query("UPDATE accounts SET balance_cents = balance_cents + $2 WHERE id = $1")
            .bind(to)
            .bind(cents)
            .execute(&mut *tx)
            .await?;
    if credited.rows_affected() == 0 {
        return Err(TransferError::UnknownAccount(to.into())); // tx dropped: rolled back
    }
    tx.commit().await?;
    Ok(())
```

`pool.begin()` checks out a connection and sends `BEGIN`; statements run on `&mut *tx`; `commit` consumes the transaction. sqlx's `Transaction` documentation states the rest: if neither `commit` nor `rollback` is called before it goes out of scope, it rolls back on drop. Every `?` in the function is therefore a rollback, and so is a panic, and so is cancellation, which in async Rust is the case Python never had to think about:

```text
start:                 [("alice", 5000), ("bob", 1000)]
alice -> bob 1500:     Ok(()) [("alice", 3500), ("bob", 2500)]
alice -> carol 1500:   Err(UnknownAccount("carol")) [("alice", 3500), ("bob", 2500)]
bob -> alice 9000:     Err("database: new row for relation \"accounts\" violates check constraint \"accounts_balance_cents_check\"") [("alice", 3500), ("bob", 2500)]
  debited alice inside the transaction; calling the fraud service
cancelled at 200 ms:   Err(Elapsed(())) [("alice", 3500), ("bob", 2500)]
```

The third line is the `CHECK (balance_cents >= 0)` constraint doing the validation, inside the transaction, with no read-then-check race. The last is a transfer whose future was dropped by a 200 ms timeout between its debit and its credit: the transaction was open, the debit was in it, and nothing reached the table. Dropping a future runs the destructors of everything it holds ([tasks, cancellation and structured concurrency](/learn/rust/concurrency-and-async/tasks-cancellation-and-structured-concurrency) covers cancel safety), and `Transaction`'s destructor queues a `ROLLBACK` (its source comment: the rollback happens on the next use of the connection, including when it returns to the pool, since a destructor cannot `.await`).

Two consequences for design. Code that must happen exactly once and is not in the database (sending an email, charging a card) must not sit between `begin` and `commit` unless you are prepared for it to happen and the transaction to roll back; write an outbox row in the transaction and send afterwards. And the slow call in the middle of that transaction held a connection *and a row lock on alice's account* for its whole duration; every other transfer from alice waited behind it.

This app's AI budget is the textbook use of an explicit lock inside a transaction, from `crates/core/src/ai/budget.rs`:

```rust repo:crates/core/src/ai/budget.rs
        let txn = self.db.begin().await?;
        txn.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO ai_usage (user_id, day, input_tokens, output_tokens, requests) VALUES ($1, $2, 0, 0, 0) \
             ON CONFLICT (user_id, day) DO NOTHING",
            [user_id.into(), day.into()],
        ))
        .await?;
        // The row lock serialises one learner's concurrent reservations.
        let row = AiUsage::find_by_id((user_id, day))
            .lock_exclusive()
            .one(&txn)
            .await?
```

Ensure the row exists (an upsert that does nothing if it does), then `SELECT ... FOR UPDATE` it, decide, update, commit. Two concurrent requests from one learner serialise on the row instead of both reading the same remaining budget. When the budget is exhausted the code calls `txn.rollback()` explicitly before returning the refusal; every error path in between relies on drop.

## Single-statement upserts

When a write is "insert, or update if it exists", two round trips are a race. Two simultaneous requests both check, both see nothing, and both insert. With a unique constraint one of them fails; without one, you have a duplicate. 200 pairs of simultaneous enrolment requests against the lesson database:

```rust
/// One statement: the primary key decides.
pub async fn enrol(pool: &PgPool, user: i64, track: &str) -> sqlx::Result<bool> {
    let inserted = sqlx::query(
        "INSERT INTO enrolments (user_id, track) VALUES ($1, $2) \
         ON CONFLICT (user_id, track) DO NOTHING",
    )
    .bind(user)
    .bind(track)
    .execute(pool)
    .await?;
    Ok(inserted.rows_affected() == 1)
}
```

```text
check, then insert     400 requests, 200 failed, 200 rows
  first failure: error returned from database: duplicate key value violates unique constraint "enrolments_pkey" at line 666
ON CONFLICT DO NOTHING 400 requests, 0 failed, 200 rows
```

Every pair raced (199 or 200 of 200 in three runs, on a multi-threaded runtime with four connections). The constraint kept the data right; the users got 500s for a double click. This app writes progress the same way, through SeaORM's query builder, in `crates/core/src/services/progress.rs`:

```rust repo:crates/core/src/services/progress.rs
        // Upsert returning the row: one statement, one round trip, no
        // read-modify-write race.
        let row = LessonProgress::insert(model)
            .on_conflict(
                sea_query::OnConflict::columns([lesson_progress::Column::UserId, lesson_progress::Column::LessonSlug])
                    .update_columns([
                        lesson_progress::Column::Status,
                        lesson_progress::Column::CompletedAt,
                        lesson_progress::Column::UpdatedAt,
                    ])
                    .to_owned(),
            )
            .exec_with_returning(&self.db)
            .await?;
```

`INSERT ... ON CONFLICT (user_id, lesson_slug) DO UPDATE ... RETURNING *`: the composite primary key decides, and the row comes back in the same round trip. The shared rate limiter in `services/rate_limit.rs` goes further: a conditional `ON CONFLICT DO UPDATE ... WHERE ... RETURNING` decides whether a request is allowed and records it, so replicas cannot both take the last slot. [Data and migrations](/learn/case-study-ascend/the-system/data-and-migrations) walks through every upsert in the schema.

## SeaORM, as this codebase uses it

SeaORM describes itself as an async and dynamic ORM; it runs on sqlx's pools and drivers. An entity is a struct with a derive that generates the column enum, the `Entity` type and an `ActiveModel`, the mutable twin in which each field is `Set(value)`, `NotSet` or `Unchanged`, so an update sends only the columns you set:

```rust repo:crates/core/src/entities/lesson_progress.rs
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize)]
#[sea_orm(table_name = "lesson_progress")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub user_id: Uuid,
    #[sea_orm(primary_key, auto_increment = false)]
    pub lesson_slug: String,
    pub status: String,
    pub completed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}
```

Where it helps this codebase: CRUD on thirteen entity types without hand-written mapping; typed filters and projections (`ProgressService::summary` selects distinct solved problem slugs with `.select_only().column(...).distinct()`); the upsert above, typed by column; and `TransactionTrait`, so a service can take `&impl ConnectionTrait` and run inside or outside a transaction (`activity::record(&txn, ...)` is called both ways).

Where it drops to SQL, and why. `grep` for `from_sql_and_values` finds it in eleven files under `crates/core/src`, and the reasons repeat. Postgres features the builder does not express or expresses worse: time-zone arithmetic (`now() AT TIME ZONE ...` in `activity.rs`), `make_interval` and `GREATEST` in the rate limiter's conditional upsert, advisory locks. Single statements that must stay single for correctness, where a builder chain would tempt someone to split them. Dynamic filtering, which is supposed to be an ORM's strength: the admin user search, the most dynamic query in the app, is SQL whose optional filters are written as `($1::text IS NULL OR u.email ILIKE $1)`, so one statement with bound `NULL`s serves every combination. And most migrations, which are `CREATE TABLE` strings inside SeaORM's migration trait. That is the usual shape of an ORM codebase that works: the ORM for the 80% that is CRUD, SQL for the 20% where Postgres is the point, and one connection type for both.

A small thing worth copying: `status` is a `String` column, and the service converts with `LessonStatus::as_str()` on the way in and string comparison on the way out (`p.status == "completed"`). A Postgres enum or a `CHECK` constraint plus a SeaORM `DeriveActiveEnum` would make an invalid status unrepresentable in both places; [make illegal states unrepresentable](/learn/rust/errors-and-types/make-illegal-states-unrepresentable) has the argument.

## sqlx, SeaORM or Diesel

| | sqlx | SeaORM | Diesel (+ `diesel-async`) |
|---|---|---|---|
| You write | SQL strings | Rust builder calls; SQL when needed | A typed query DSL generated from `table!` declarations |
| Checked at compile time | With `query!` and a database or `.sqlx` cache: columns, types, nullability | Column names and Rust types; not that the SQL runs | The whole query against the declared schema, no database needed |
| Dynamic queries | `QueryBuilder` | Natural | Possible, with boxed queries and some type gymnastics |
| Relations, N+1 help | None; you write the join | Related entities, `find_with_related`, a loader for 1-N | Joins and `belonging_to` grouping |
| Async | Native | Native (on sqlx) | Diesel is synchronous; `diesel-async` adds async connections reusing the DSL |
| Downloads, last 90 days (crates.io, 13 Dec 2026) | 70.8 million | 7.0 million | 14.9 million (`diesel-async` 8.1 million) |

The numbers need the same caveat as in the axum lesson: sqlx is pulled in by SeaORM and others, so its count includes theirs. The community's centre of gravity for new async services is sqlx, with SeaORM the common choice when a team wants an ORM, and Diesel strong where it started: a mature, carefully typed DSL with the best compile-time guarantees that need no database.

This course's position: **sqlx with `query_as` and integration tests for a new service**, adding `query!` and the offline cache when the team will maintain it; SeaORM when the domain is mostly CRUD over many tables or needs dynamic filtering, accepting that you will still write SQL for the interesting 20%; Diesel when compile-time checking without a database matters more than async ergonomics. Never two of them for one database: two sets of types for the same rows drift.

## N+1 in Rust clothing

The opening's loop, measured against the lesson database (200 orders, 3 lines each; best of 20 runs on one pooled connection; sqlx 0.9.0, Postgres 17.11 in Docker, same Ryzen 9 9950X3D under WSL2; three runs agreed within 15%):

| Shape | Statements | Time |
|---|---|---|
| Loop: one query per order | 201 | 267–301 ms |
| One `JOIN`, one row per line | 1 | 1.7–1.9 ms |
| Orders, then lines `WHERE order_id = ANY($1)` | 2 | 3.1–3.5 ms |
| (one `SELECT 1` round trip, for scale) | 1 | 1.3–2.5 ms |

A round trip to the container is unusually slow on this machine (Docker's port proxy under WSL2), which inflates every number but not the ratio: the loop's cost is round trips times N, and the fixes are bounded. [ORMs and N+1](/learn/databases/data-modeling-and-evolution/orms-and-n-plus-one) covers the language-neutral detection and the trade-offs between a join (one round trip, duplicated parent columns) and a batch (two round trips, no duplication). In Rust the shapes are:

- **A join** into a flat `Vec` of rows, grouped in Rust: best for one-to-few.
- **`= ANY($1)` with a `Vec<i64>` bound as an array**, then a `HashMap` group: best for one-to-many, and the shape both exercises below use. Postgres accepts the array as one parameter however long it is, unlike an `IN ($1, $2, ...)` list built per call.
- **A loader**: SeaORM's `find_with_related` and its loader for 1-N relations batch the same way; in GraphQL services, a DataLoader per request.

N+1 hides in Rust in three places Python's does not: an `async fn` called in a `for` loop over rows (the `.await` makes each call a round trip, but nothing in the code looks like a query), `futures::future::join_all` over the same calls (concurrent, so faster, but N statements and N connections taken from the pool at once), and a trait method like the exercise's `lines_for` that hides the SQL from the caller. This app has a mild cousin: `ProgressService::summary` awaits seven queries one after another, and the first five do not depend on each other; `tokio::try_join!` would overlap them across pooled connections, at the cost of five connections per dashboard view.

## Migrations: append-only, checked at boot

The repository's rule, in `CLAUDE.md`:

```text repo:CLAUDE.md
- Migrations are append-only. Add a new one; never edit a shipped migration.
```

Migrations live in the repository, numbered, and the database records which ones it has applied. Editing one that already ran changes nothing on the databases that ran it, so development, CI and production silently diverge. sqlx's migrator enforces the rule mechanically: it stores a checksum of each applied file and refuses to start when one changed. With `sqlx::migrate::Migrator::run` at boot against the lesson database, then an edit to the shipped file:

```text
first boot:  Ok(())
second boot: Ok(())
after edit:  error: migration 20261213090000 was previously applied but has been modified
```

They run at boot, before the server binds, under a Postgres advisory lock so that replicas starting together apply each one once; sqlx's `Migrator` takes `pg_advisory_lock` itself unless you call `set_locking(false)`. This app does the same around SeaORM's migrator, in `crates/api/src/migrate.rs`:

```rust repo:crates/api/src/migrate.rs
    // A transaction-scoped lock on one pooled connection, held while the
    // migrations run on others; committing releases it. A replica that
    // crashes mid-run drops its connection, which releases the lock too.
    let lock = db.begin().await?;
    lock.execute_raw(Statement::from_string(
        DbBackend::Postgres,
        format!("SELECT pg_advisory_xact_lock({MIGRATION_LOCK_KEY})"),
    ))
    .await?;
```

and adds the case sqlx's migrator does not handle the way this app wants: a rollback. Redeploying the previous binary after a release that migrated means the schema is *ahead* of the code. `sea-orm-migration` (like sqlx, whose migrator reports `VersionMissing`) refuses to start when the database has a migration the binary does not know; `migrate.rs` plans first and boots without migrating when the database is merely ahead, refusing only when the histories diverged. That is safe only because every migration is expand-and-contract: additive first, destructive only once no running code needs the old shape ([schema migrations at scale](/learn/databases/data-modeling-and-evolution/schema-migrations-at-scale) covers the pattern; [data and migrations](/learn/case-study-ascend/the-system/data-and-migrations) walks through this app's plan table). Startup order beyond migrations belongs to [configuration and start-up](/learn/rust/services-in-rust/configuration-and-startup).

## Testing against a real Postgres

Mocks of a database test your mocks. The SQL, the constraints, the `ON CONFLICT` target and the transaction boundaries are only exercised by a real Postgres, and Rust services test against one in two common shapes.

**A database per test**, with `#[sqlx::test]`. Its documentation: for every annotated function a new test database is created, migrations from `./migrations` are applied, and the test receives a `PgPool`; databases of passing tests are dropped, failing ones are kept for inspection.

```rust
use sqlx::PgPool;

pub async fn enrol(pool: &PgPool, user: i64, track: &str) -> sqlx::Result<bool> {
    let done = sqlx::query(
        "INSERT INTO enrolments (user_id, track) VALUES ($1, $2) \
         ON CONFLICT (user_id, track) DO NOTHING",
    )
    .bind(user)
    .bind(track)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

// A fresh database for this test, created from DATABASE_URL and dropped
// when the test passes.
#[sqlx::test(migrations = false)]
async fn enrolling_twice_keeps_one_row(pool: PgPool) -> sqlx::Result<()> {
    sqlx::raw_sql("CREATE TABLE enrolments (user_id bigint, track text, PRIMARY KEY (user_id, track))")
        .execute(&pool)
        .await?;
    assert!(enrol(&pool, 1, "rust").await?);
    assert!(!enrol(&pool, 1, "rust").await?, "the second enrolment inserts nothing");
    Ok(())
}
```

Perfect isolation, at the cost of a `CREATE DATABASE` and a migration run per test, and a `DATABASE_URL` whose user may create databases.

**One database per run, isolated by data.** This app's API tests, `crates/api/tests/api.rs`, migrate a shared database once per test binary:

```rust repo:crates/api/tests/api.rs
    MIGRATED
        .get_or_init(|| async {
            let db = state::connect_db(&cfg).await.expect("connect");
            migration::Migrator::up(&db, None).await.expect("migrate");
        })
```

`MIGRATED` is a `tokio::sync::OnceCell`, so the first test to arrive migrates and the rest wait. Each test then builds the production router with its own pool and drives it in-process with `oneshot`, and registers its own uniquely named user and its own client IP (so the per-IP rate limits, which live in Postgres, are not shared). Tests run in parallel against one schema because no two touch the same rows. The file's header states the policy for a missing database: without `TEST_DATABASE_URL` the tests print a notice and pass locally, and with `CI` set they fail, so CI can never pass by skipping. The cost of this shape is discipline: a test that counts all rows in a table, or truncates one, breaks its neighbours. [Testing Rust services](/learn/rust/services-in-rust/testing-rust-services) covers test layout and fakes; the exercises below use fakes for what fakes are good at, counting statements and transactions, while the real database tests what only it can.

## Try it locally

The measured programs are in `solutions/examples/rust/services-in-rust/databases-with-sqlx-and-seaorm/`. With Docker:

```bash
docker run -d --name lesson-pg -e POSTGRES_USER=ascend -e POSTGRES_PASSWORD=ascend -p 5433:5432 postgres:17
docker exec lesson-pg psql -U ascend -c "CREATE DATABASE lesson_rust_db"
export LESSON_DATABASE_URL=postgres://ascend:ascend@localhost:5433/lesson_rust_db
```

Copy the files into a crate's `src/bin/` whose dependencies match `solutions/examples/rust/Cargo.toml` (sqlx 0.9 with `postgres`, `runtime-tokio`, `macros` and `migrate`), then:

```bash
cargo run --bin seed          # creates the tables: "seeded 201 orders"
cargo run --bin habit         # the injection: 201 orders for a customer with none
cargo run --release --bin n_plus_one
cargo run --bin pool          # fast C fails with PoolTimedOut after about 600 ms
cargo run --bin tx            # every failed or cancelled transfer leaves the balances alone
cargo run --bin race          # about 200 of 400 check-then-insert requests fail; 0 with ON CONFLICT
cargo run --bin migrate       # the edited migration is refused
```

To see the compile-time checks, add a `query!` function to the crate and build once with `DATABASE_URL=$LESSON_DATABASE_URL` and once without; then run `cargo install sqlx-cli`, `cargo sqlx prepare` with it set, and build without it again.

## What the community settled on, and where it still argues

Settled: a pool per process, created once and shared by clone; bound parameters always; transactions as values that roll back on drop; single-statement upserts over check-then-act; migrations in the repository, append-only, run before serving under a lock; integration tests against a real Postgres, in CI.

Argued:

- **Compile-time checked SQL or not.** For: the checks are real, as the nullability error shows. Against: a database or a cache in every build, and a build that depends on schema state. The middle ground many teams land on is `query!` for static queries with the offline cache checked in CI.
- **ORM or SQL.** Composable queries and less mapping code, against reading exactly what runs. In Rust the gap is smaller than in Python, because `FromRow` removes most of the mapping.
- **Migrations at boot or as a release step.** At boot is simple and correct with a lock for additive changes; a migration that takes minutes (a backfill, an index on a large table) belongs in a separate step, because every replica waits behind it.

## When to break the rule

- **Dynamic SQL you cannot express with binds**: a sort column, a table chosen at run time. Map the input through a `match` to a fixed set of `&'static str`, or use `QueryBuilder`; reach for `AssertSqlSafe` only for strings with no request data in them, with a comment saying so.
- **A transaction spanning a slow call**: when the slow call's result must be atomic with the write, use the outbox or an idempotency key instead of holding the transaction; if you truly must, set a `statement_timeout` and a short lock timeout inside it.
- **N+1 that stays small**: three related rows looked up once per admin page view are not worth a batching layer. The fix is for loops whose N grows with data.

## How it fails in production

**Symptom: p99 latency jumps to exactly the acquire timeout and requests fail with `PoolTimedOut`, while the database's CPU and active-query count are low.** Diagnosis: connections held across non-database awaits (an HTTP call inside a transaction, a `PoolConnection` kept across a stream), so the pool is checked out but idle; `pg_stat_activity` shows sessions in state `idle in transaction`. Fix: do slow work before `begin` or after `commit`; set `idle_in_transaction_session_timeout` on the database so a leaked transaction is killed, not inherited.

**Symptom: after scaling from two replicas to four, deploys fail with `FATAL: sorry, too many clients already` from Postgres.** Diagnosis: four replicas times the pool size, doubled during the rolling deploy, exceeds `max_connections`. Fix: the arithmetic in `railway.ts`, done again for four replicas (lower `DATABASE_POOL_MAX`, or put a pooler such as PgBouncer in front); this app's boot-time budget check logs the warning before the outage if someone reads it.

**Symptom: a few hundred 500s a day with "duplicate key value violates unique constraint", always on create endpoints, never reproducible locally.** Diagnosis: check-then-insert racing under double clicks and client retries; the measured race above failed half its requests. Fix: `INSERT ... ON CONFLICT DO NOTHING` (or `DO UPDATE ... RETURNING`), and map a genuine unique violation to 409 in the service.

**Symptom: production boot fails after a "harmless" fix to an old migration's typo; staging, rebuilt from scratch, is fine.** Diagnosis: the migration was edited after it shipped; sqlx's checksum refuses it (with SeaORM's migrator, production silently keeps the old schema while fresh databases get the new one). Fix: revert the edit and add a new migration; CI can diff the migrations directory against `main` and reject modifications.

## What a reviewer flags

- **`format!` or `AssertSqlSafe` with request data in SQL.** Bind it; identifiers through a `match`.
- **A query inside a loop over rows.** `= ANY($1)`, a join, or a loader.
- **`if !exists { insert }`.** One statement with `ON CONFLICT`.
- **An `.await` on anything but the database between `begin` and `commit`.** Move it out, or use an outbox.
- **A side effect outside the database inside a transaction.** It cannot roll back.
- **`fetch_one` where zero rows is a valid answer.** `fetch_optional`, and a `NotFound` the boundary maps to 404.
- **An edited migration in a diff.** Add a new one.
- **A pool size chosen without the replica count and the deploy overlap.** Do the multiplication in the config, with a comment.

## Exercises

```exercise
id: two-queries-and-one-statement
title: "Fix it: an order page that makes 1 + N queries, and an enrolment race"
prompt: |
  Two functions written against a small `Store` trait in which each method is one SQL statement.
  The test file's fake store counts statements and yields to the runtime on each, as a round
  trip does, so concurrent callers interleave.

  - `order_history` makes one query per order: 51 queries for 50 orders. Make it at most two,
    whatever the number of orders, keeping each order's lines in order.
  - `enrol` checks and then inserts. Two simultaneous requests (a double click) both see "not
    enrolled", and the second insert fails on the unique constraint. Make it one statement that
    cannot race, and keep enrolling twice harmless.

  The trait declares its methods the way a public async trait should, as `fn ... -> impl
  Future<Output = T> + Send`, so every implementation's future can be spawned; the fake
  implements them with `async fn`. Leave the types and the `Store` trait as they are. Done when
  the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    //! The order-history page and track enrolment, written against a small
    //! `Store` trait so the queries they make can be counted.

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Order {
        pub id: u64,
        pub customer: u64,
        pub total_cents: u64,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Line {
        pub order_id: u64,
        pub sku: String,
        pub quantity: u32,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum DbError {
        /// The insert hit a unique constraint (Postgres error 23505).
        UniqueViolation,
        Unavailable,
    }

    /// One method is one SQL statement, one round trip to the database.
    ///
    /// The methods are declared as `fn ... -> impl Future<Output = ...> + Send`
    /// rather than `async fn`, so every implementation's future is `Send` and a
    /// caller can `tokio::spawn` it. Implementations may still be `async fn`.
    pub trait Store {
        /// `SELECT ... FROM orders WHERE customer = $1 ORDER BY id`
        fn orders_for(&self, customer: u64)
        -> impl Future<Output = Result<Vec<Order>, DbError>> + Send;
        /// `SELECT ... FROM order_lines WHERE order_id = $1 ORDER BY id`
        fn lines_for(&self, order_id: u64) -> impl Future<Output = Result<Vec<Line>, DbError>> + Send;
        /// `SELECT ... FROM order_lines WHERE order_id = ANY($1) ORDER BY order_id, id`
        fn lines_for_orders(
            &self,
            order_ids: &[u64],
        ) -> impl Future<Output = Result<Vec<Line>, DbError>> + Send;
        /// `SELECT EXISTS (SELECT 1 FROM enrolments WHERE user_id = $1 AND track = $2)`
        fn is_enrolled(
            &self,
            user: u64,
            track: &str,
        ) -> impl Future<Output = Result<bool, DbError>> + Send;
        /// `INSERT INTO enrolments (user_id, track) VALUES ($1, $2)`: fails with
        /// `UniqueViolation` if the row exists.
        fn insert_enrolment(
            &self,
            user: u64,
            track: &str,
        ) -> impl Future<Output = Result<(), DbError>> + Send;
        /// `INSERT ... ON CONFLICT (user_id, track) DO NOTHING`: returns whether a
        /// row was inserted.
        fn insert_enrolment_if_absent(
            &self,
            user: u64,
            track: &str,
        ) -> impl Future<Output = Result<bool, DbError>> + Send;
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct OrderWithLines {
        pub order: Order,
        pub lines: Vec<Line>,
    }

    /// A customer's orders, oldest first, each with its lines in order.
    pub async fn order_history<S: Store>(
        store: &S,
        customer: u64,
    ) -> Result<Vec<OrderWithLines>, DbError> {
        let orders = store.orders_for(customer).await?;
        let mut history = Vec::new();
        for order in orders {
            let lines = store.lines_for(order.id).await?;
            history.push(OrderWithLines { order, lines });
        }
        Ok(history)
    }

    /// Enrols `user` in `track`. Enrolling twice is not an error.
    pub async fn enrol<S: Store>(store: &S, user: u64, track: &str) -> Result<(), DbError> {
        if !store.is_enrolled(user, track).await? {
            store.insert_enrolment(user, track).await?;
        }
        Ok(())
    }
test_file:
  rust: |
    use std::collections::HashSet;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use exercise::*;

    /// An in-memory `Store` that counts statements. Every call yields to the
    /// runtime first, as a real round trip would, so concurrent callers interleave.
    /// It is `Sync` (a `Mutex` and an atomic), so its futures are `Send` as the
    /// trait requires.
    #[derive(Default)]
    struct FakeStore {
        orders: Vec<Order>,
        lines: Vec<Line>,
        enrolments: Mutex<HashSet<(u64, String)>>,
        queries: AtomicUsize,
    }

    impl FakeStore {
        fn with_orders(customer: u64, n: u64) -> FakeStore {
            let mut store = FakeStore::default();
            for id in 1..=n {
                store.orders.push(Order {
                    id,
                    customer,
                    total_cents: id * 100,
                });
                for i in 0..2 {
                    store.lines.push(Line {
                        order_id: id,
                        sku: format!("SKU-{id}-{i}"),
                        quantity: 1,
                    });
                }
            }
            store
        }

        async fn round_trip(&self) {
            self.queries.fetch_add(1, Ordering::Relaxed);
            tokio::task::yield_now().await;
        }
    }

    impl Store for FakeStore {
        async fn orders_for(&self, customer: u64) -> Result<Vec<Order>, DbError> {
            self.round_trip().await;
            Ok(self
                .orders
                .iter()
                .filter(|o| o.customer == customer)
                .cloned()
                .collect())
        }

        async fn lines_for(&self, order_id: u64) -> Result<Vec<Line>, DbError> {
            self.round_trip().await;
            Ok(self
                .lines
                .iter()
                .filter(|l| l.order_id == order_id)
                .cloned()
                .collect())
        }

        async fn lines_for_orders(&self, order_ids: &[u64]) -> Result<Vec<Line>, DbError> {
            self.round_trip().await;
            Ok(self
                .lines
                .iter()
                .filter(|l| order_ids.contains(&l.order_id))
                .cloned()
                .collect())
        }

        async fn is_enrolled(&self, user: u64, track: &str) -> Result<bool, DbError> {
            self.round_trip().await;
            Ok(self
                .enrolments
                .lock()
                .unwrap()
                .contains(&(user, track.to_owned())))
        }

        async fn insert_enrolment(&self, user: u64, track: &str) -> Result<(), DbError> {
            self.round_trip().await;
            if self
                .enrolments
                .lock()
                .unwrap()
                .insert((user, track.to_owned()))
            {
                Ok(())
            } else {
                Err(DbError::UniqueViolation)
            }
        }

        async fn insert_enrolment_if_absent(&self, user: u64, track: &str) -> Result<bool, DbError> {
            self.round_trip().await;
            Ok(self
                .enrolments
                .lock()
                .unwrap()
                .insert((user, track.to_owned())))
        }
    }

    #[tokio::test]
    async fn history_returns_each_order_with_its_own_lines() {
        let store = FakeStore::with_orders(7, 3);
        let history = order_history(&store, 7).await.unwrap();
        let ids: Vec<u64> = history.iter().map(|h| h.order.id).collect();
        assert_eq!(ids, vec![1, 2, 3], "orders oldest first");
        for h in &history {
            let skus: Vec<&str> = h.lines.iter().map(|l| l.sku.as_str()).collect();
            let want = vec![
                format!("SKU-{}-0", h.order.id),
                format!("SKU-{}-1", h.order.id),
            ];
            assert_eq!(skus, want, "lines of order {}", h.order.id);
        }
    }

    #[tokio::test]
    async fn history_costs_two_queries_however_many_orders() {
        let store = FakeStore::with_orders(7, 50);
        let history = order_history(&store, 7).await.unwrap();
        assert_eq!(history.len(), 50);
        assert!(
            store.queries.load(Ordering::Relaxed) <= 2,
            "50 orders should cost at most 2 queries (orders, then all their lines), made {}",
            store.queries.load(Ordering::Relaxed)
        );
    }

    #[tokio::test]
    async fn a_customer_with_no_orders_gets_an_empty_history() {
        let store = FakeStore::with_orders(7, 3);
        let history = order_history(&store, 99).await.unwrap();
        assert!(history.is_empty(), "got {history:?}");
    }

    #[tokio::test]
    async fn enrolling_twice_is_not_an_error() {
        let store = FakeStore::default();
        assert_eq!(enrol(&store, 1, "rust").await, Ok(()));
        assert_eq!(enrol(&store, 1, "rust").await, Ok(()));
        assert_eq!(store.enrolments.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn two_concurrent_enrolments_both_succeed() {
        let store = FakeStore::default();
        // Two browser tabs click "Enrol" at once.
        let (a, b) = tokio::join!(enrol(&store, 1, "rust"), enrol(&store, 1, "rust"));
        assert_eq!(a, Ok(()), "first request");
        assert_eq!(b, Ok(()), "second request: a double click is not an error");
        assert_eq!(
            store.enrolments.lock().unwrap().len(),
            1,
            "one enrolment row"
        );
    }

    #[tokio::test]
    async fn enrolling_costs_one_statement() {
        let store = FakeStore::default();
        enrol(&store, 1, "rust").await.unwrap();
        assert_eq!(
            store.queries.load(Ordering::Relaxed),
            1,
            "check-then-insert is two round trips and a race; one statement does both"
        );
    }
hints:
  - "The trait already has a batch query: `lines_for_orders` takes every order id at once (`WHERE order_id = ANY($1)`)."
  - "Group the lines by `order_id` in a `HashMap<u64, Vec<Line>>`, then walk the orders in their original order and take each one's lines out of the map."
  - "`insert_enrolment_if_absent` is `INSERT ... ON CONFLICT DO NOTHING`: the database's constraint decides, in one round trip, so there is no gap between a check and an insert."
  - "Calling a trait method declared as `fn ... -> impl Future` is the same as calling an `async fn`: `store.lines_for_orders(&ids).await?`. Why the trait is written that way is in [async traits and lifetimes](/learn/rust/concurrency-and-async/async-traits-and-lifetimes)."
time_limit_ms: 3000
```

```exercise
id: let-drop-roll-back
title: "Make it idiomatic: let `?` and drop roll the transaction back"
prompt: |
  `transfer` debits, credits and records a transfer in one transaction, written against traits
  shaped like sqlx's `Pool::begin` and `Transaction`. It is correct and every test passes,
  including one that cancels the transfer half-way. But every statement is followed by a `match`
  that rolls back by hand, and the hand-written rollback has a flaw: `tx.rollback().await?`
  returns the rollback's error, if there is one, instead of the error that caused it.

  The reviewer asks for the shape sqlx's documentation describes: a transaction that is dropped
  before `commit` rolls back, so the function is its happy path with `?`. No `.rollback(` calls
  and no `Err(e) =>` arms in `transfer`. The traits declare their methods as `fn ... -> impl
  Future<Output = T> + Send`, the form an `async fn` desugars to with the `Send` bound written
  in; you still call them with `.await`. Leave the traits and `BankError` as they are.

  Done when the tests still pass, clippy is quiet, and neither pattern remains.
languages: [rust]
starter:
  rust: |
    //! Moving credit between two accounts in one transaction, written against a
    //! small `Bank` trait shaped like sqlx's `Pool::begin` and `Transaction`.

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum BankError {
        UnknownAccount(String),
        InsufficientFunds { account: String, balance: u64 },
        Unavailable,
    }

    /// The methods are declared as `fn ... -> impl Future<Output = ...> + Send`
    /// rather than `async fn`, so every implementation's future is `Send` and a
    /// caller can `tokio::spawn` it. Implementations may still be `async fn`.
    pub trait Bank {
        type Tx: Transaction;

        /// `BEGIN` on a pooled connection.
        fn begin(&self) -> impl Future<Output = Result<Self::Tx, BankError>> + Send;
    }

    /// Like `sqlx::Transaction`: dropping one that was neither committed nor
    /// rolled back rolls it back.
    pub trait Transaction {
        /// `UPDATE accounts SET balance = balance - $2 WHERE id = $1 AND balance >= $2`
        fn debit(
            &mut self,
            account: &str,
            cents: u64,
        ) -> impl Future<Output = Result<(), BankError>> + Send;
        /// `UPDATE accounts SET balance = balance + $2 WHERE id = $1`
        fn credit(
            &mut self,
            account: &str,
            cents: u64,
        ) -> impl Future<Output = Result<(), BankError>> + Send;
        /// `INSERT INTO transfers (...) VALUES (...) RETURNING id`
        fn record(
            &mut self,
            from: &str,
            to: &str,
            cents: u64,
        ) -> impl Future<Output = Result<u64, BankError>> + Send;
        fn commit(self) -> impl Future<Output = Result<(), BankError>> + Send;
        fn rollback(self) -> impl Future<Output = Result<(), BankError>> + Send;
    }

    /// Moves `cents` from one account to another and returns the transfer's id.
    /// Either all three statements take effect or none does.
    pub async fn transfer<B: Bank>(
        bank: &B,
        from: &str,
        to: &str,
        cents: u64,
    ) -> Result<u64, BankError> {
        let mut tx = bank.begin().await?;
        match tx.debit(from, cents).await {
            Ok(()) => {}
            Err(e) => {
                tx.rollback().await?;
                return Err(e);
            }
        }
        match tx.credit(to, cents).await {
            Ok(()) => {}
            Err(e) => {
                tx.rollback().await?;
                return Err(e);
            }
        }
        let id = match tx.record(from, to, cents).await {
            Ok(id) => id,
            Err(e) => {
                tx.rollback().await?;
                return Err(e);
            }
        };
        match tx.commit().await {
            Ok(()) => Ok(id),
            Err(e) => Err(e),
        }
    }
test_file:
  rust: |
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use exercise::*;

    /// An in-memory bank. A transaction applies its statements to a private copy
    /// of the balances and publishes them on commit, so uncommitted work is
    /// invisible; dropping it uncommitted counts as a rollback, as in sqlx. It is
    /// `Send` and `Sync` (an `Arc`, a `Mutex` and atomics), as the traits require.
    #[derive(Default)]
    struct Ledger {
        balances: Mutex<HashMap<String, u64>>,
        transfers: AtomicU64,
        fail_record: AtomicBool,
        fail_commit: AtomicBool,
        begun: AtomicU32,
        committed: AtomicU32,
        rolled_back: AtomicU32,
    }

    #[derive(Clone)]
    struct FakeBank(Arc<Ledger>);

    struct FakeTx {
        ledger: Arc<Ledger>,
        balances: HashMap<String, u64>,
        finished: bool,
    }

    impl FakeBank {
        fn new(accounts: &[(&str, u64)]) -> FakeBank {
            let ledger = Ledger::default();
            for (name, cents) in accounts {
                ledger
                    .balances
                    .lock()
                    .unwrap()
                    .insert(name.to_string(), *cents);
            }
            FakeBank(Arc::new(ledger))
        }

        fn balance(&self, account: &str) -> u64 {
            self.0.balances.lock().unwrap()[account]
        }

        fn open_transactions(&self) -> u32 {
            self.0.begun.load(Ordering::Relaxed)
                - self.0.committed.load(Ordering::Relaxed)
                - self.0.rolled_back.load(Ordering::Relaxed)
        }
    }

    impl Bank for FakeBank {
        type Tx = FakeTx;

        async fn begin(&self) -> Result<FakeTx, BankError> {
            tokio::task::yield_now().await;
            self.0.begun.fetch_add(1, Ordering::Relaxed);
            Ok(FakeTx {
                ledger: Arc::clone(&self.0),
                balances: self.0.balances.lock().unwrap().clone(),
                finished: false,
            })
        }
    }

    impl FakeTx {
        fn finish_rolled_back(&mut self) {
            if !self.finished {
                self.finished = true;
                self.ledger.rolled_back.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    impl Transaction for FakeTx {
        async fn debit(&mut self, account: &str, cents: u64) -> Result<(), BankError> {
            tokio::task::yield_now().await;
            let balance = self
                .balances
                .get_mut(account)
                .ok_or_else(|| BankError::UnknownAccount(account.to_owned()))?;
            if *balance < cents {
                return Err(BankError::InsufficientFunds {
                    account: account.to_owned(),
                    balance: *balance,
                });
            }
            *balance -= cents;
            Ok(())
        }

        async fn credit(&mut self, account: &str, cents: u64) -> Result<(), BankError> {
            tokio::task::yield_now().await;
            let balance = self
                .balances
                .get_mut(account)
                .ok_or_else(|| BankError::UnknownAccount(account.to_owned()))?;
            *balance += cents;
            Ok(())
        }

        async fn record(&mut self, _from: &str, _to: &str, _cents: u64) -> Result<u64, BankError> {
            tokio::task::yield_now().await;
            if self.ledger.fail_record.load(Ordering::Relaxed) {
                return Err(BankError::Unavailable);
            }
            Ok(self.ledger.transfers.load(Ordering::Relaxed) + 1)
        }

        async fn commit(mut self) -> Result<(), BankError> {
            tokio::task::yield_now().await;
            if self.ledger.fail_commit.load(Ordering::Relaxed) {
                // A failed COMMIT leaves nothing applied; the drop below rolls back.
                return Err(BankError::Unavailable);
            }
            self.finished = true;
            *self.ledger.balances.lock().unwrap() = std::mem::take(&mut self.balances);
            self.ledger.transfers.fetch_add(1, Ordering::Relaxed);
            self.ledger.committed.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }

        async fn rollback(mut self) -> Result<(), BankError> {
            tokio::task::yield_now().await;
            self.finish_rolled_back();
            Ok(())
        }
    }

    impl Drop for FakeTx {
        fn drop(&mut self) {
            self.finish_rolled_back();
        }
    }

    fn bank() -> FakeBank {
        FakeBank::new(&[("alice", 5_000), ("bob", 1_000)])
    }

    #[tokio::test]
    async fn a_transfer_moves_the_money_and_commits() {
        let bank = bank();
        assert_eq!(transfer(&bank, "alice", "bob", 1_500).await, Ok(1));
        assert_eq!(bank.balance("alice"), 3_500);
        assert_eq!(bank.balance("bob"), 2_500);
        assert_eq!(bank.0.committed.load(Ordering::Relaxed), 1, "one commit");
        assert_eq!(bank.open_transactions(), 0, "no transaction left open");
    }

    #[tokio::test]
    async fn insufficient_funds_changes_nothing() {
        let bank = bank();
        let got = transfer(&bank, "bob", "alice", 9_999).await;
        assert_eq!(
            got,
            Err(BankError::InsufficientFunds {
                account: "bob".into(),
                balance: 1_000
            })
        );
        assert_eq!((bank.balance("alice"), bank.balance("bob")), (5_000, 1_000));
        assert_eq!(
            bank.0.rolled_back.load(Ordering::Relaxed),
            1,
            "the transaction is rolled back"
        );
        assert_eq!(bank.open_transactions(), 0, "no transaction left open");
    }

    #[tokio::test]
    async fn an_unknown_destination_undoes_the_debit() {
        let bank = bank();
        let got = transfer(&bank, "alice", "carol", 100).await;
        assert_eq!(got, Err(BankError::UnknownAccount("carol".into())));
        assert_eq!(
            bank.balance("alice"),
            5_000,
            "the debit must not survive a failed credit"
        );
        assert_eq!(bank.0.rolled_back.load(Ordering::Relaxed), 1);
        assert_eq!(bank.open_transactions(), 0, "no transaction left open");
    }

    #[tokio::test]
    async fn a_failed_record_undoes_both_updates() {
        let bank = bank();
        bank.0.fail_record.store(true, Ordering::Relaxed);
        assert_eq!(
            transfer(&bank, "alice", "bob", 100).await,
            Err(BankError::Unavailable)
        );
        assert_eq!((bank.balance("alice"), bank.balance("bob")), (5_000, 1_000));
        assert_eq!(bank.open_transactions(), 0, "no transaction left open");
    }

    #[tokio::test]
    async fn a_failed_commit_is_reported_and_leaves_nothing_open() {
        let bank = bank();
        bank.0.fail_commit.store(true, Ordering::Relaxed);
        assert_eq!(
            transfer(&bank, "alice", "bob", 100).await,
            Err(BankError::Unavailable)
        );
        assert_eq!((bank.balance("alice"), bank.balance("bob")), (5_000, 1_000));
        assert_eq!(bank.open_transactions(), 0, "no transaction left open");
    }

    #[tokio::test]
    async fn a_cancelled_transfer_rolls_back() {
        let bank = bank();
        // The client disconnects: the handler's future is dropped part-way.
        let mut fut = Box::pin(transfer(&bank, "alice", "bob", 100));
        let polled = futures::poll!(fut.as_mut());
        assert!(polled.is_pending(), "the transfer should still be running");
        let polled = futures::poll!(fut.as_mut());
        assert!(polled.is_pending(), "the transfer should still be running");
        drop(fut);
        assert_eq!((bank.balance("alice"), bank.balance("bob")), (5_000, 1_000));
        assert_eq!(
            bank.open_transactions(),
            0,
            "dropping the future rolled back"
        );
    }
forbid:
  - pattern: '\.rollback\s*\('
    message: "Let the transaction roll back when it is dropped: return the error with `?`."
  - pattern: 'Err\(\s*\w+\s*\)\s*=>'
    message: "No `match` arms that handle the error by hand: `?` returns it, and dropping `tx` rolls back."
hints:
  - "`?` returns from `transfer`, which drops `tx`; the fake transaction, like sqlx's, counts that as a rollback."
  - "Only the success path needs to say anything: `tx.commit().await?;` and then `Ok(id)`."
  - "The `+ Send` on the traits' futures changes nothing for `transfer`; [async traits and lifetimes](/learn/rust/concurrency-and-async/async-traits-and-lifetimes) explains why a public trait spells it out."
time_limit_ms: 3000
```

## Senior signals

- You treat the pool as a fixed number of slots shared by every replica and every deploy overlap, do the `max_connections` arithmetic in the config, and know that a starved pool looks like latency at the acquire timeout with an idle database.
- You never hold a connection or a transaction across an `.await` that is not the database, and can explain why the types will not stop you.
- You bind every value, read sqlx 0.9's `SqlSafeStr` error as the design working, and use `AssertSqlSafe` only for strings with no request data.
- You can say what `query!` checks (columns, types, nullability) by talking to Postgres at build time, and what offline mode and `cargo sqlx prepare --check` cost.
- You rely on drop-means-rollback for errors, panics and cancellation, and keep side effects that cannot roll back out of transactions.
- You write "insert or update" as one statement with `ON CONFLICT`, and turn 1 + N into a join or `= ANY($1)`, with the numbers to justify it.
- You can choose between sqlx, SeaORM and Diesel for a team and say what each costs, and you keep migrations append-only, run at boot under a lock, and compatible with the previous release.

## Check yourself

```quiz
- q: |-
    What happens when you build this with sqlx 0.9?

    ```rust fails
    use sqlx::PgPool;

    pub async fn find(pool: &PgPool, email: &str) -> sqlx::Result<Option<(i64,)>> {
        let sql = format!("SELECT id FROM customers WHERE email = '{email}'");
        sqlx::query_as(&sql).fetch_optional(pool).await
    }
    ```
  options: ["It compiles, and is open to SQL injection through `email`", "It compiles, and the email is escaped by sqlx before sending", "It fails: `query_as` needs `DATABASE_URL` at compile time", "It fails: a dynamic SQL string does not implement `SqlSafeStr`"]
  answer: 3
  explanation: >-
    sqlx 0.9 accepts &'static str as SQL, or a string wrapped in AssertSqlSafe after you have audited it, so a format!-built String is a compile error that points you at bind parameters. Wrapping it in AssertSqlSafe would compile and be injectable. sqlx never escapes values interpolated into the string; and only the query! macros, not query_as, need a database to compile.
- q: >-
    A handler begins a sqlx transaction, debits an account, then awaits a call to a fraud service. The client disconnects and axum drops the handler's future during that call. What happens to the debit?
  options: ["It stays pending until Postgres's idle timeout aborts it", "It is committed, since the statement already succeeded", "It is rolled back, as dropping the transaction queues a ROLLBACK", "The process panics, because a transaction was dropped open"]
  answer: 2
  explanation: >-
    Dropping the future drops the Transaction it holds, and sqlx's Transaction rolls back on drop: it queues a ROLLBACK that runs the next time the connection is used, including when it returns to the pool. A statement inside a transaction is not visible to others until commit. Nothing panics; sqlx designed drop to be the rollback path.
- q: >-
    A pool has max_connections 2 and acquire_timeout 500 ms. Two requests each acquire a connection and then await a 1.5 s HTTP call before their next query. A third request arrives 100 ms later and needs one quick query. What does it get, and when?
  options: ["A `PoolTimedOut` error about 500 ms after it started waiting", "A Postgres error: too many clients for the connection limit", "Its result at once, since sqlx opens an extra connection", "Its result after about 1.5 s, when a connection is released"]
  answer: 0
  explanation: >-
    Both connections are checked out and idle while their holders wait on HTTP, so the third request waits for the acquire timeout and fails with PoolTimedOut, here about 600 ms after start. The pool never exceeds max_connections, so Postgres is never asked for more, and it does not wait past the timeout for a release. The fix is not holding connections across slow non-database awaits.
- q: |-
    Reviewing this service function, which change do you ask for?

    ```rust
    use sqlx::PgPool;

    pub async fn follow(pool: &PgPool, user: i64, author: i64) -> sqlx::Result<()> {
        let (exists,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM follows WHERE user_id = $1 AND author_id = $2)",
        )
        .bind(user)
        .bind(author)
        .fetch_one(pool)
        .await?;
        if !exists {
            sqlx::query("INSERT INTO follows (user_id, author_id) VALUES ($1, $2)")
                .bind(user)
                .bind(author)
                .execute(pool)
                .await?;
        }
        Ok(())
    }
    ```
  options: ["Retry the insert on any error, since a duplicate means it is done", "Use `fetch_optional` for the check, since the row may not exist", "One `INSERT ... ON CONFLICT DO NOTHING` relying on the primary key", "Wrap both statements in a transaction so the check and insert are atomic"]
  answer: 2
  explanation: >-
    Two concurrent calls can both see exists = false and both insert, so one fails on the unique constraint (or duplicates if there is none). A plain READ COMMITTED transaction does not prevent that: both reads still see no row. A single upsert lets the constraint decide in one round trip. EXISTS always returns one row, so fetch_one is right, and retrying on any error hides real failures.
- q: >-
    With DATABASE_URL set, sqlx::query!("SELECT max(total_cents) AS largest FROM orders WHERE customer_id = $1", id) is assigned to row, and the function returns Ok(row.largest) as sqlx::Result<i64>. total_cents is NOT NULL. What happens?
  options: ["It compiles, and returns 0 for a customer with no orders", "It fails: aggregates cannot be used inside the `query!` macro", "It compiles, and panics at run time for a customer with no orders", "It fails: `row.largest` is `Option<i64>`, since `max` can be NULL"]
  answer: 3
  explanation: >-
    The macro asks Postgres to describe the statement at compile time, and Postgres reports the max() result column as nullable, because an aggregate over no rows is NULL whatever the column's constraint. So the field is Option<i64> and returning it as i64 is a type error: the empty-customer case is caught at build time rather than as a run-time decode error.
```
