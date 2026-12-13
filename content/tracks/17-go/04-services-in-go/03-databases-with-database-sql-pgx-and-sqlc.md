---
slug: databases-with-database-sql-pgx-and-sqlc
title: "Databases in Go: the pool, transactions, pgx and sqlc"
description: How Go services talk to Postgres with the SQL in plain view. sql.DB as a pool and the four settings that cause incidents, contexts, closing rows and checking their error, NULLs, transactions with a deferred rollback and retries, pgx's native interface, sqlc's generated code against an ORM, the N+1 query measured, and migrations that deploy safely.
minutes: 55
difficulty: medium
tags: [go, golang, database-sql, postgres, pgx, sqlc, transactions, connection-pool, migrations, n-plus-one, services]
---
A Python service reaches Postgres through SQLAlchemy. An engine owns the pool, a session per request tracks objects, and relationships load themselves when you touch them:

```python
engine = create_engine(DATABASE_URL)

def orders_with_items(customer_id: int) -> list[Order]:
    with Session(engine) as session:
        orders = session.scalars(select(Order).where(Order.customer_id == customer_id)).all()
        for order in orders:
            order.items  # lazy load: one SELECT per order, issued by the ORM
        return orders
```

Ported to Go in the first month, the same function opens the database where it needs it and loops the way the ORM did behind the scenes. It compiles, it returns the right orders, and it is wrong in five ways:

```go
func ordersWithItems(customerID int64) ([]Order, error) {
	db, err := sql.Open("pgx", dsn())
	if err != nil {
		return nil, err
	}
	rows, err := db.Query("SELECT id, total_cents FROM orders WHERE customer_id = $1", customerID)
	if err != nil {
		return nil, err
	}
	var orders []Order
	for rows.Next() {
		var o Order
		rows.Scan(&o.ID, &o.TotalCents)
		o.Items, err = itemsFor(db, o.ID) // one more query per order
		if err != nil {
			return nil, err
		}
		orders = append(orders, o)
	}
	return orders, nil
}
```

Called ten times against a local Postgres 17 holding one customer with 100 orders of 3 items (Go 1.27.1, pgx 5.13.0, on this track's 32-thread Ryzen 9 9950X3D under WSL2, with Postgres in Docker), then compared with the version this lesson builds:

```text
habit, call  1: 100 orders, 2 connections open on the server
habit, call  5: 100 orders, 10 connections open on the server
habit, call 10: 100 orders, 20 connections open on the server
habit: 70.764ms per call
idiom, call 10: 100 orders, 3 items in order 1
idiom: 1.445ms per call, pool {MaxOpenConnections:0 OpenConnections:1 InUse:0 Idle:1 WaitCount:0 WaitDuration:0s MaxIdleClosed:0 MaxIdleTimeClosed:0 MaxLifetimeClosed:0}
```

1. **`sql.Open` per call builds a new pool per call.** Nothing closes it, so each call leaves two idle connections on the server: twenty after ten calls. At request rate, that is `too many clients already` within a minute.
2. **101 queries for one page.** The ORM's lazy load became an explicit loop: one query for the orders, one per order for its items. Most of the 70 ms is that.
3. **No context.** `Query` instead of `QueryContext`: when the client disconnects or the request's deadline passes, the queries keep running.
4. **The rows are never closed and their error never checked.** On the early `return`, the result set stays open and holds a connection; and if the connection drops halfway through, `rows.Next()` returns `false` and the function returns a short list as if it were complete.
5. **`rows.Scan`'s error is ignored**, so a type mismatch produces zero values instead of a failure.

Go teams talk to Postgres with the SQL in plain view: a pool opened once, a context on every call, rows closed and checked, transactions with a deferred rollback, and either `database/sql` or pgx underneath, often with sqlc generating the scanning code. This lesson takes those in order. The databases track explains the server side of each topic, and this lesson links it rather than repeating it.

## `*sql.DB` is a pool, not a connection

`sql.Open` does not connect to anything. It returns a `*sql.DB`, a concurrency-safe pool that opens connections on demand, reuses them, and closes them according to four settings. You call `sql.Open` once in `main`, pass the `*sql.DB` to whatever needs it (the module's lesson on [structure and dependency injection](/learn/go/services-in-go/structure-and-dependency-injection) wires it), and `Close` it at shutdown. Every method on it borrows a connection for the duration of one call, or until a `Rows` or `Tx` you hold is finished.

The defaults are written for a program that runs a few queries, not for a service:

```go
limited := openPool(func(db *sql.DB) {
	db.SetMaxOpenConns(10)
	db.SetMaxIdleConns(10)
	db.SetConnMaxLifetime(30 * time.Minute)
	db.SetConnMaxIdleTime(5 * time.Minute)
})
```

| Setting | What it bounds | Default | The incident with the default |
|---|---|---|---|
| `SetMaxOpenConns` | Connections in use plus idle | 0: unlimited | A traffic spike opens a connection per concurrent query until Postgres refuses (`max_connections` is 100 on this server, for every replica of every service together) |
| `SetMaxIdleConns` | Connections kept open between uses | 2 | Every burst opens connections and then closes all but two: constant churn at 6 to 7 ms per new connection |
| `SetConnMaxLifetime` | Age of a connection before it is retired | 0: forever | A database failover, a DNS change or a load balancer that silently drops old connections leaves the pool holding dead or misrouted connections |
| `SetConnMaxIdleTime` (Go 1.15) | Time a connection may sit unused | 0: forever | Idle connections held through the quiet hours, counted against `max_connections` |

The same burst of 30 concurrent 50 ms queries, twice, through a pool with the defaults and one with the settings above:

```text
SELECT 1 on a new connection: 6.695ms, on a pooled one: 536µs
default 1   81ms  open=2  idle=2  waited=0  for 0s     closed as idle surplus=28
limited 1  165ms  open=10 idle=10 waited=20 for 1.767s closed as idle surplus=0
default 2   83ms  open=2  idle=2  waited=0  for 0s     closed as idle surplus=56
limited 2  153ms  open=10 idle=10 waited=40 for 3.298s closed as idle surplus=0
```

Read both lines of each round. The default pool finished faster because it opened 30 connections at once, and then closed 28 of them; the next burst opened 28 new ones. Each new Postgres connection is a new server process and 6 to 7 ms here (five runs), against half a millisecond for a query on a pooled one. Multiply 30 by ten replicas and you have used three times this server's connection limit. The limited pool kept 10 connections and made 20 queries wait, which `WaitCount` and `WaitDuration` report: those two counters, exported as metrics, are how you see a pool that is too small before users do. The sizing arithmetic (replicas times pool size against `max_connections`, and where PgBouncer fits) is in [connection management](/learn/databases/storage-and-scale/connection-management); the Go side is that every limit is yours to set, because the default for the one that matters most is "none".

## Contexts, rows and their errors

Every query method has a `Context` variant, and services use only those: `QueryContext`, `QueryRowContext`, `ExecContext`, `BeginTx`. The context is the request's, so its deadline and its cancellation reach the database call: with pgx, a cancelled context interrupts the network read at once and the connection is discarded (its default handler sets a deadline on the socket; `CancelRequestContextWatcherHandler` sends Postgres a cancel request instead), so a handler never sits waiting on a query nobody wants. The [context lesson](/learn/go/concurrency/context-and-cancellation) covers propagation; here the rule is just "never `Query` without it".

The rows loop has one shape, and each line of it is load-bearing:

```go
rows, err := db.QueryContext(ctx,
	"SELECT id, total_cents FROM orders WHERE customer_id = $1 ORDER BY id", customerID)
if err != nil {
	return nil, fmt.Errorf("query orders: %w", err)
}
defer rows.Close()
var orders []Order
index := map[int64]int{} // order id -> position in orders
var ids []int64
for rows.Next() {
	var o Order
	if err := rows.Scan(&o.ID, &o.TotalCents); err != nil {
		return nil, fmt.Errorf("scan order: %w", err)
	}
	index[o.ID] = len(orders)
	ids = append(ids, o.ID)
	orders = append(orders, o)
}
if err := rows.Err(); err != nil {
	return nil, fmt.Errorf("read orders: %w", err)
}
```

**`defer rows.Close()`** returns the connection on every path. The `Rows.Close` documentation says rows close themselves when `Next` returns `false`, which is why the habit works on the happy path; any early return leaves them open. A common belief is that the garbage collector eventually cleans up. It does not: `database/sql` sets no finalizer on `Rows`. What it does have is a goroutine that closes the rows when their query's context is cancelled. Measured:

```text
3 calls, no Close, after two GCs: in use=3 open=3
one more call with a cancellable context: in use=4
after cancel: in use=3
without Err: sum=281 over 9 rows, err=<nil>
```

Three leaked result sets held three connections through two forced collections; the one whose context was cancelled came back, and the ones on `context.Background()` never will. With a `MaxOpenConns` limit, a leak like this ends in every request waiting for a connection that no one will return; without a limit, it ends at the server's connection limit.

**`rows.Err()`** is the only place a failure during iteration is reported. `Next` returns `false` both at the end of the results and when reading the next row fails. The last line above comes from summing `100 / (10 - i)` for `i` from 1 to 20: the server failed with a division by zero at the tenth row, the loop saw nine rows and stopped, and without the `Err` check the function returned 281 and no error. On a real network the same thing happens when a connection drops in the middle of a large result.

Two more pieces of the API carry judgement:

- **No rows is an error from `QueryRow`.** `Scan` returns `sql.ErrNoRows`; check it with `errors.Is` and turn it into your domain's `ErrNotFound` at the repository boundary, so handlers never import `database/sql`. pgx's own `pgx.ErrNoRows` matches `sql.ErrNoRows` with `errors.Is` too (measured: both `true`). A `Query` that returns no rows is not an error; the loop simply runs zero times.
- **NULL needs a type that can say so.** Scanning a NULL into a `string` fails. `sql.Null[T]` (generic, Go 1.22) replaced the zoo of `sql.NullString`, `sql.NullInt64` and friends; a pointer (`*string`) also works and reads well in structs that go on to JSON. Often the best answer is in the SQL: `COALESCE(note, '')` when "no note" and "empty note" mean the same thing to your code.

### Prepared statements

`db.PrepareContext` returns a `*sql.Stmt` that `database/sql` prepares lazily on each connection it runs on, and re-prepares when it lands on a new one. With pgx as the driver you rarely need it: pgx's documentation lists "automatic statement preparation and caching", so every parameterised query is prepared once per connection and reused. Parameters (`$1`) are not string formatting: the values travel separately from the SQL, which is why they are the defence against SQL injection, and why `fmt.Sprintf` into a query string is the one thing a reviewer will not let through. The caching interacts with connection poolers: a pooler that hands each transaction a different server connection breaks server-side prepared statements unless it supports them, and pgx's `QueryExecMode` setting exists to change how statements are sent in that case.

## Transactions: begin, defer the rollback, commit

A transaction pins one connection until it commits or rolls back. Every path out of the function must finish it, and the idiom makes that structural:

```go
// withTx runs fn in a transaction, commits if fn returns nil and rolls back
// otherwise, including when fn panics.
func withTx(ctx context.Context, db *sql.DB, opts *sql.TxOptions, fn func(*sql.Tx) error) error {
	tx, err := db.BeginTx(ctx, opts)
	if err != nil {
		return fmt.Errorf("begin: %w", err)
	}
	defer tx.Rollback() // after a successful Commit this is a no-op returning sql.ErrTxDone
	if err := fn(tx); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("commit: %w", err)
	}
	return nil
}
```

The deferred `Rollback` is safe after `Commit` because a `Tx` can be finished once; the second call does nothing and returns `sql.ErrTxDone`:

```text
Commit: <nil>
Rollback after Commit: sql: transaction has already been committed or rolled back
```

So one `defer` covers every early return, every error from `fn`, and a panic unwinding through it, and there is no `Rollback` call on any error path to forget. The `BeginTx` documentation adds the context rule: if the context is cancelled, `database/sql` rolls the transaction back, and `Commit` returns an error. The helper is also where cross-cutting transaction policy goes, isolation level and retries:

```text
Read Committed withdraw 100 and 250 from 1000:
  attempt 1 reads balance 1000
  result: <nil> final balance: 750
Repeatable Read withdraw 100 and 250 from 1000:
  attempt 1 reads balance 1000
  attempt 1: could not serialize access due to concurrent update (40001); retrying
  attempt 2 reads balance 900
  result: <nil> final balance: 650
```

Two withdrawals race: the second reads the balance, the first commits a withdrawal of 100, and the second writes `balance - 250` from what it read. Under Postgres's default, READ COMMITTED, the result is 750: the 100 vanished, a lost update with no error anywhere. Under REPEATABLE READ, Postgres refuses the second write with SQLSTATE 40001, and the helper's retry (match `*pgconn.PgError` with `errors.As`, check `Code == "40001"`, run the whole function again, a bounded number of times) produces the right 650. Retrying means the function passed to the helper must be safe to run twice: no side effects outside the transaction. Which anomalies each level allows, and why `SELECT ... FOR UPDATE` or an atomic `UPDATE ... SET balance = balance - $1` avoids the race at READ COMMITTED, is the subject of [isolation levels and anomalies](/learn/databases/relational-fundamentals/isolation-levels-and-anomalies).

**Never hold a transaction across a network call.** A transaction holds its connection, its row locks and Postgres's oldest-snapshot horizon for as long as it is open. Calling a payment provider inside one turns the provider's 3-second timeout into 3 seconds of a pool slot and a locked row, for every request in flight. Do the remote call before the transaction, or after it, and record its outcome in a second transaction (the outbox pattern, when you need both to happen).

## pgx: the native interface

`database/sql` is an interface with drivers behind it, and for Postgres the driver Go teams choose is pgx (here through `pgx/v5/stdlib`, which registers the `"pgx"` driver name). pgx also has its own interface, which skips `database/sql` entirely. Its README, in the section "Choosing Between the pgx and database/sql Interfaces", says the pgx interface is faster, that Postgres features such as LISTEN/NOTIFY and COPY are not available through `database/sql`, and recommends the native interface when the application targets only Postgres and no other library needs `database/sql`.

The native pool is `pgxpool`, whose defaults are already service-shaped (from its `ParseConfig` documentation: at most the greater of 4 or the number of CPUs, connections retired after an hour, idle ones after 30 minutes):

```go
func newPool(ctx context.Context) (*pgxpool.Pool, error) {
	cfg, err := pgxpool.ParseConfig(dsn())
	if err != nil {
		return nil, err
	}
	cfg.MaxConns = 10
	cfg.MaxConnLifetime = 30 * time.Minute
	cfg.MaxConnIdleTime = 5 * time.Minute
	return pgxpool.NewWithConfig(ctx, cfg)
}

func recentOrders(ctx context.Context, pool *pgxpool.Pool, customerID int64, limit int) ([]Order, error) {
	rows, err := pool.Query(ctx, `
		SELECT id, customer_id, total_cents, note, created_at
		FROM orders
		WHERE customer_id = @customer AND total_cents >= @min
		ORDER BY id DESC
		LIMIT @limit`,
		pgx.NamedArgs{"customer": customerID, "min": 1090, "limit": limit})
	if err != nil {
		return nil, err
	}
	return pgx.CollectRows(rows, pgx.RowToStructByName[Order])
}
```

`pgx.CollectRows` iterates, scans each row with the function you give it, closes the rows and returns `rows.Err()`, which removes the whole loop and its three ways to go wrong. `RowToStructByName` matches columns to fields by name (case-insensitively, or by a `db:"…"` tag) and fails if they do not line up, so adding a column to the `SELECT` without adding the field is an error, not a silent drop. `NamedArgs` rewrites `@name` to positional parameters. What pgx adds beyond ergonomics, measured on the same machine:

```text
batch: 100 queries, one round trip, 1.64ms (order 1 has 3 items)
2000 INSERTs: 996ms; COPY of 2000 rows: 3.2ms
```

A `pgx.Batch` queues many queries and sends them in one round trip: 100 queries in 1.6 ms, where 100 separate queries took about 50 ms. `CopyFrom` uses Postgres's COPY protocol for bulk loads: 2,000 rows in 3 ms against a second for row-by-row inserts. LISTEN/NOTIFY (`Conn.WaitForNotification`), Postgres arrays as Go slices (the `= ANY($1)` with a `[]int64` used below), `jsonb`, ranges and the other Postgres types come with it. The README's "faster" is about the driver's own CPU and allocations: for the two-query load below, the native interface and `database/sql` over pgx measured the same within noise (1.2 ms each), because a half-millisecond round trip to a container dominates. Choose the native interface for the Postgres features; count the speed only where a profile says the driver matters.

## sqlc: write SQL, generate the Go

Hand-written scanning is where the rows-loop bugs live, and every query needs a struct that matches its columns. sqlc removes that code. Its documentation describes the workflow in three steps: you write SQL queries, run sqlc to generate Go code with type-safe interfaces to them, and write application code that calls the generated methods. The queries, annotated with a name and a result kind:

```sql
-- name: GetOrder :one
SELECT * FROM orders WHERE id = $1;

-- name: ListOrders :many
SELECT * FROM orders
WHERE customer_id = $1
ORDER BY id;

-- name: ItemsForOrders :many
SELECT order_id, sku, qty FROM order_items
WHERE order_id = ANY(@order_ids::bigint[])
ORDER BY order_id, id;

-- name: CreateOrder :one
INSERT INTO orders (customer_id, total_cents, note)
VALUES ($1, $2, $3)
RETURNING *;

-- name: SetNote :execrows
UPDATE orders SET note = sqlc.narg('note') WHERE id = @id;
```

```yaml
version: "2"
sql:
  - engine: "postgresql"
    schema: "schema.sql"
    queries: "query.sql"
    gen:
      go:
        package: "db"
        out: "db"
        sql_package: "pgx/v5"
```

`sqlc generate` (v1.31.1 here) reads the schema and the queries, checks every query against the schema, and writes ordinary Go. Part of what it produced:

```go
type DBTX interface {
	Exec(context.Context, string, ...interface{}) (pgconn.CommandTag, error)
	Query(context.Context, string, ...interface{}) (pgx.Rows, error)
	QueryRow(context.Context, string, ...interface{}) pgx.Row
}

func New(db DBTX) *Queries {
	return &Queries{db: db}
}

type Queries struct {
	db DBTX
}

func (q *Queries) WithTx(tx pgx.Tx) *Queries {
	return &Queries{
		db: tx,
	}
}
```

```go
func (q *Queries) ItemsForOrders(ctx context.Context, orderIds []int64) ([]ItemsForOrdersRow, error) {
	rows, err := q.db.Query(ctx, itemsForOrders, orderIds)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var items []ItemsForOrdersRow
	for rows.Next() {
		var i ItemsForOrdersRow
		if err := rows.Scan(&i.OrderID, &i.Sku, &i.Qty); err != nil {
			return nil, err
		}
		items = append(items, i)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	return items, nil
}
```

The generated loop is the idiom from earlier in this lesson, written by a machine that never forgets `Close` or `Err`. `DBTX` is satisfied by a pool, a single connection and a transaction, so the same `Queries` runs inside `withTx` through `WithTx`. The nullable `note` column became `pgtype.Text` (with `database/sql` it would be `sql.NullString`; an `emit_pointers_for_null_types` option gives `*string`). And the SQL is checked when you generate, not when a request hits it. A typo in a column name:

```text
# package db
query.sql:10:23: column "quantity" does not exist
```

What sqlc does not do is dynamic SQL. Each annotated query is one fixed statement, so a search endpoint with eight optional filters and a user-chosen sort order does not fit. The documented workaround for optional values is `sqlc.narg` with `COALESCE` (the `SetNote` query above takes a nullable `note`), and the same trick extends to filters (`WHERE ($1::text IS NULL OR status = $1)`), which works and which the planner handles less well than a query built for the filters actually present. For the handful of truly dynamic queries, teams write them by hand next to the generated code, or use a small query builder for those alone.

## The ORM question

GORM and ent exist, are widely used, and are reasonable choices in the right place. GORM is reflection-based and close to ActiveRecord: struct tags describe tables, and `Preload` fetches associations (its documentation shows `Preload` issuing a second query with `WHERE user_id IN (...)`, the same fix this lesson uses by hand). ent describes itself as an entity framework with the schema defined as Go code and static typing through code generation, which puts it closer to sqlc's model than to GORM's.

The "no ORM" camp, which is most of the Go community's public writing on the subject, argues three things. **Hidden queries**: an ORM decides when to query, so an N+1 or a full-table load is invisible in the code that causes it. **Reflection and magic**: struct tags interpreted at run time, behaviour that depends on naming conventions, errors at run time that sqlc reports at generate time. **The abstraction leaks anyway**: every serious Postgres feature (`FOR UPDATE SKIP LOCKED`, `ON CONFLICT`, CTEs, `jsonb` operators) ends up as raw SQL inside the ORM.

| | `database/sql` or pgx by hand | sqlc | ent | GORM |
|---|---|---|---|---|
| You write | SQL and the scanning code | SQL | Go schema and query-builder calls | Go structs and method chains |
| Checked against the schema | At run time | At generate time | At generate time | At run time |
| Queries visible in review | Yes | Yes | As builder code | No: inferred from calls |
| Dynamic queries | Yes, with care | No | Yes | Yes |
| Postgres-specific features | All | All | Through extensions or raw SQL | Through raw SQL |

This course's position: SQL in the open, with sqlc for the static queries and pgx (natively, or under `database/sql` when another library needs it) underneath, and hand-written SQL for the few dynamic ones. An ORM is a reasonable choice for an admin back office or an internal CRUD service where developer time dominates, the data is small, and nobody will tune a query; ent in particular when the domain is a graph of entities. It is a poor choice for the hot path of a service whose queries you will need to read, explain and tune.

## The N+1 query in Go clothing

Go has no lazy loading, so the N+1 query is never hidden: it is a query inside a loop, as in the habit, or a repository method called inside a loop, which is the same thing one function call away. The fixes are the ones every data layer uses, and the [ORMs and N+1](/learn/databases/data-modeling-and-evolution/orms-and-n-plus-one) lesson covers them from the database's side. Measured here, loading 100 orders and their 300 items through one warm pool (median of 20 runs each; three runs of the program agreed within 20%):

| Strategy | Queries | Time |
|---|---|---|
| A query per order | 101 | 49 ms |
| One `JOIN` | 1 | 0.72 ms |
| Orders, then `WHERE order_id = ANY($1)` with a `[]int64` | 2 | 1.2 ms |
| The same through pgx's native interface | 2 | 1.2 ms |
| pgx `Batch` of 100 per-order queries | 100, one round trip | 1.6 ms |

The cost of N+1 is round trips, not query work: each of the 101 queries is fast, and each pays about half a millisecond of network and protocol. The `JOIN` repeats each order's columns on every item row, which is fine here and wasteful for wide parents with many children; `= ANY($1)` fetches each order once and the children in one more query, and it composes with sqlc (the `ItemsForOrders` query above). A batch is the fallback when the per-row queries are genuinely different.

## Migrations

Schema changes ship as numbered migration files in the repository, applied by a tool that records which ones have run. Three tools cover most Go teams:

| | golang-migrate | goose | Atlas |
|---|---|---|---|
| Files | A pair per version: `…_create_users.up.sql` and `.down.sql` | One `.sql` file with `-- +goose Up` and `-- +goose Down` sections, or Go functions | Versioned files it plans by diffing a desired schema, or a declarative schema it applies directly |
| A failed migration | Leaves the database marked "dirty"; its FAQ says to fix it by hand and `force` the version | Rolled back with its transaction (each migration runs in one by default) | Caught earlier where its lint checks apply |
| Worth knowing | CLI and library; uses a Postgres advisory lock so two instances do not migrate at once | `-- +goose NO TRANSACTION` for statements that cannot run in one (`CREATE INDEX CONCURRENTLY`); `embed.FS` support ships migrations inside the binary | Checks for destructive changes and locking DDL in CI; some features are commercial |

Whichever tool, three practices make migrations deploy safely. **Forward only in production**: down migrations are for your laptop; a production rollback is a new forward migration, because a "down" that drops a column drops its data. **Run migrations as a step of the deploy, once**, before the new version starts, not from every replica's `main` at boot, where ten replicas race for the lock and a slow migration blocks every replica's readiness. **Expand and contract**: every migration must work with both the version of the code running now and the one about to run, so a rename is "add the new column, write both, backfill, read the new one, stop writing the old, drop it" across several deploys. [Schema migrations at scale](/learn/databases/data-modeling-and-evolution/schema-migrations-at-scale) measures the locks each DDL takes, and [CI/CD and deployment](/learn/senior-craft/software-craft/ci-cd-and-deployment) ties the steps to the versions that are live.

Testing all of this against a real Postgres, started per test package in a container, belongs to the testing module's lesson on testing with dependencies; this lesson's exercises use the other half of that strategy, a fake that counts what the code under test does.

## When to break the rules

- **Short-lived tools.** A one-shot migration script or CLI may use `context.Background()` and the default pool settings; it runs one query at a time and exits.
- **`database/sql` on purpose.** When a library you depend on takes a `*sql.DB` (a migration tool, a job queue, a tracing wrapper), use pgx through its `stdlib` adapter and keep one pool; the adapter's documentation shows `(*sql.Conn).Raw` reaching the underlying `*pgx.Conn` where you need COPY or LISTEN.
- **READ COMMITTED without retries.** Most transactions are single atomic statements or use `FOR UPDATE`, and do not need a higher isolation level or a retry loop. Add both where the transaction reads, decides and writes based on what it read.
- **An ORM for the back office.** As above: where nobody will tune the queries and developer time is the cost that matters.

## How it fails in production

**`FATAL: sorry, too many clients already` during a traffic spike.** Symptom: errors from every service sharing the database, starting minutes into a spike or a deploy. Diagnosis: `pg_stat_activity` shows hundreds of idle connections; one service has `MaxOpenConns` unset, or calls `sql.Open` per request. Fix: one pool per process, `SetMaxOpenConns` sized from the arithmetic (replicas times pool size below `max_connections`, with room for migrations and humans), a pooler in front when that arithmetic does not close.

**Requests hang until they time out, and the database is idle.** Symptom: latency climbs to the request timeout; Postgres shows few active queries. Diagnosis: the pool's `WaitCount` and `WaitDuration` climb; a goroutine dump shows handlers parked in `database/sql.(*DB).conn`; the connections are held by unclosed `Rows` or by transactions waiting on a network call. Fix: `defer rows.Close()` everywhere (neither `go vet` nor staticcheck reported the leak in this lesson's example, so review is the check), no remote calls inside transactions, and an alert on wait time.

**Errors after a database failover that never clear.** Symptom: a burst of connection errors after a failover or a proxy restart, continuing long after the database is healthy. Diagnosis: pooled connections point at the old primary or were dropped by the proxy, and with no `ConnMaxLifetime` nothing replaces them. Fix: `SetConnMaxLifetime` (tens of minutes, shorter than whatever drops connections on the path) and `SetConnMaxIdleTime`; pgxpool retires connections after an hour by default.

**Totals that are slightly wrong, with no error anywhere.** Symptom: balances or counters that drift from the audit log under concurrency. Diagnosis: a read-then-write transaction at READ COMMITTED, the lost update measured above. Fix: an atomic `UPDATE`, `SELECT ... FOR UPDATE`, or REPEATABLE READ with a retry on 40001 in the transaction helper.

## What a reviewer flags

- **`sql.Open` anywhere but `main` (or its wiring).** Fix: open once, pass the pool in, close at shutdown.
- **A pool with no `SetMaxOpenConns`, lifetime or idle time.** Fix: set all four, deliberately, and export `db.Stats()`.
- **`Query`, `QueryRow` or `Exec` without `Context`.** Fix: the `Context` variant with the request's context.
- **A rows loop without `defer rows.Close()` or without `rows.Err()`.** Fix: both, or `pgx.CollectRows`, or sqlc.
- **An ignored `Scan` error.** Fix: check it, and wrap it with the query's purpose.
- **A query inside a loop.** Fix: a `JOIN`, `= ANY($1)`, or a batch.
- **`tx.Rollback()` on each error path.** Fix: `defer tx.Rollback()` right after `BeginTx`, or a `withTx` helper.
- **A remote call between `BeginTx` and `Commit`.** Fix: move it out, and use an outbox when both must happen.
- **`fmt.Sprintf` building SQL with values.** Fix: parameters; for identifiers, a whitelist.
- **`sql.ErrNoRows` returned to the handler.** Fix: translate to the domain's `ErrNotFound` in the repository.

## Try it locally

The exercise sandbox has no database, so the programs behind this lesson's numbers run on your machine. They are in the course repository under `solutions/examples/go/services-in-go/databases-with-database-sql-pgx-and-sqlc/`, one program per file. Start a Postgres, make a module with one directory per program, and run them:

```bash
docker run -d --name go-lesson-pg -e POSTGRES_USER=lesson -e POSTGRES_PASSWORD=lesson \
  -e POSTGRES_DB=lesson -p 55432:5432 postgres:17
export DATABASE_URL=postgres://lesson:lesson@localhost:55432/lesson

mkdir dbplay && cd dbplay && go mod init dbplay
for p in setup habit pool rows tx nplus1 pgx sqlc_orders; do
  mkdir -p $p && cp <path-to-the-examples>/$p.go $p/main.go
done
go mod tidy

go run ./setup     # seeded 100 orders and 300 items
go run ./habit     # connections climbing by two per call; the idiom about 50 times faster
go run ./pool      # the default pool closing 28 connections per burst; the limited one waiting
go run ./rows      # in use stays at 3 after GC; 281 over 9 rows with no error
go run ./tx        # 750 under READ COMMITTED, a 40001 and a retry to 650 under REPEATABLE READ
go run ./nplus1    # 101 queries against 1 and 2
docker exec go-lesson-pg psql -U lesson -c "SELECT count(*) FROM pg_stat_activity WHERE datname = 'lesson'"
```

Your times will differ (a local Postgres without Docker's port forwarding answers in a fraction of the half-millisecond measured here); the ratios and the counts will not. For sqlc, `go install github.com/sqlc-dev/sqlc/cmd/sqlc@v1.31.1`, put the schema from `setup.go`, the queries and the `sqlc.yaml` above in one directory, and run `sqlc generate`; then misspell a column and run it again. Stop the container with `docker rm -f go-lesson-pg` when you are done.

## Exercises

The sandbox has no database and no sockets, so both exercises run your code against a real `*sql.DB` whose driver is a small fake, defined in the test file: an in-memory database that counts the queries it receives, the result sets still open, and the transactions begun and not finished. Leaked rows, a missing `rows.Err()`, an N+1 loop and a transaction left open are all visible to it, deterministically.

```exercise
id: orders-in-two-queries
title: "Fix it: a rows loop that leaks, hides errors and queries per order"
prompt: |
  `OrdersWithItems` loads a customer's orders and each order's items. It
  is the habit from the start of this lesson: it runs one query for the
  orders and one more per order, it never closes its rows, so an early
  return holds a connection, it never checks `rows.Err()`, so a failure
  halfway through the rows looks like the end of the results, and it
  ignores the caller's context.

  The tests run it against a real `*sql.DB` whose driver is a fake that
  counts queries, open result sets and connections in use. Fix it so that:

  - it uses at most two queries however many orders there are (the
    `QueryItemsForOrders` constant takes every order id at once, as a
    `[]int64`);
  - every result set is closed and every connection returned, on every
    path, including when a query fails;
  - a failure while reading rows is returned as an error, not a short
    result;
  - every query runs with the caller's `ctx`.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"database/sql"
    )

    type Item struct {
    	SKU string
    	Qty int
    }

    type Order struct {
    	ID         int64
    	TotalCents int64
    	Items      []Item
    }

    // The queries the orders database answers. QueryItemsForOrders takes a
    // []int64 of order ids as its one argument.
    const (
    	QueryOrders         = "SELECT id, total_cents FROM orders WHERE customer_id = $1 ORDER BY id"
    	QueryItemsForOrder  = "SELECT order_id, sku, qty FROM order_items WHERE order_id = $1 ORDER BY id"
    	QueryItemsForOrders = "SELECT order_id, sku, qty FROM order_items WHERE order_id = ANY($1) ORDER BY order_id, id"
    )

    // OrdersWithItems returns a customer's orders in id order, each with its
    // items.
    func OrdersWithItems(ctx context.Context, db *sql.DB, customerID int64) ([]Order, error) {
    	rows, err := db.Query(QueryOrders, customerID)
    	if err != nil {
    		return nil, err
    	}
    	var orders []Order
    	for rows.Next() {
    		var o Order
    		if err := rows.Scan(&o.ID, &o.TotalCents); err != nil {
    			return nil, err
    		}
    		items, err := db.Query(QueryItemsForOrder, o.ID)
    		if err != nil {
    			return nil, err
    		}
    		for items.Next() {
    			var orderID int64
    			var it Item
    			if err := items.Scan(&orderID, &it.SKU, &it.Qty); err != nil {
    				return nil, err
    			}
    			o.Items = append(o.Items, it)
    		}
    		orders = append(orders, o)
    	}
    	return orders, nil
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"database/sql"
    	"database/sql/driver"
    	"errors"
    	"fmt"
    	"io"
    	"slices"
    	"testing"
    )

    // ---- a fake orders database behind a real *sql.DB ----

    type fakeDB struct {
    	orders      map[int64][][2]int64 // customer -> {id, total_cents}
    	items       map[int64][]Item     // order id -> items
    	queries     []string             // every query received, in order
    	openRows    int                  // result sets not yet closed
    	failItems   bool                 // item queries fail
    	ordersErrAt int                  // when > 0, reading row N of orders fails
    	itemsErrAt  int                  // when > 0, reading row N of items fails
    }

    // newDB returns a database where customer 7 has n orders (ids 1..n, total
    // 1000+id) of two items each.
    func newDB(t *testing.T, n int) (*fakeDB, *sql.DB) {
    	f := &fakeDB{orders: map[int64][][2]int64{}, items: map[int64][]Item{}}
    	for id := int64(1); id <= int64(n); id++ {
    		f.orders[7] = append(f.orders[7], [2]int64{id, 1000 + id})
    		f.items[id] = []Item{{fmt.Sprintf("SKU-%d-A", id), 1}, {fmt.Sprintf("SKU-%d-B", id), 2}}
    	}
    	db := sql.OpenDB(f)
    	t.Cleanup(func() { db.Close() })
    	return f, db
    }

    func (f *fakeDB) Connect(context.Context) (driver.Conn, error) { return &fakeConn{f}, nil }
    func (f *fakeDB) Driver() driver.Driver                        { return fakeDriver{} }

    type fakeDriver struct{}

    func (fakeDriver) Open(string) (driver.Conn, error) { return nil, errors.New("fake: use sql.OpenDB") }

    type fakeConn struct{ f *fakeDB }

    func (c *fakeConn) Prepare(string) (driver.Stmt, error) { return nil, errors.New("fake: no prepare") }
    func (c *fakeConn) Close() error                        { return nil }
    func (c *fakeConn) Begin() (driver.Tx, error)           { return nil, errors.New("fake: no transactions") }

    // CheckNamedValue lets a []int64 through as an argument, as pgx does.
    func (c *fakeConn) CheckNamedValue(nv *driver.NamedValue) error {
    	if _, ok := nv.Value.([]int64); ok {
    		return nil
    	}
    	return driver.ErrSkip
    }

    func (c *fakeConn) QueryContext(ctx context.Context, query string, args []driver.NamedValue) (driver.Rows, error) {
    	if err := ctx.Err(); err != nil {
    		return nil, err
    	}
    	f := c.f
    	f.queries = append(f.queries, query)
    	rows := &fakeRows{f: f}
    	switch query {
    	case QueryOrders:
    		rows.cols, rows.errAt = []string{"id", "total_cents"}, f.ordersErrAt
    		for _, o := range f.orders[args[0].Value.(int64)] {
    			rows.data = append(rows.data, []driver.Value{o[0], o[1]})
    		}
    	case QueryItemsForOrder, QueryItemsForOrders:
    		if f.failItems {
    			return nil, errors.New("fake: connection reset by peer")
    		}
    		rows.cols, rows.errAt = []string{"order_id", "sku", "qty"}, f.itemsErrAt
    		var ids []int64
    		if id, ok := args[0].Value.(int64); ok && query == QueryItemsForOrder {
    			ids = []int64{id}
    		} else if list, ok := args[0].Value.([]int64); ok && query == QueryItemsForOrders {
    			ids = slices.Sorted(slices.Values(list))
    		} else {
    			return nil, fmt.Errorf("fake: bad argument %T for %q", args[0].Value, query)
    		}
    		for _, id := range ids {
    			for _, it := range f.items[id] {
    				rows.data = append(rows.data, []driver.Value{id, it.SKU, int64(it.Qty)})
    			}
    		}
    	default:
    		return nil, fmt.Errorf("fake: unknown query %q", query)
    	}
    	f.openRows++
    	return rows, nil
    }

    type fakeRows struct {
    	f      *fakeDB
    	cols   []string
    	data   [][]driver.Value
    	next   int
    	errAt  int
    	closed bool
    }

    func (r *fakeRows) Columns() []string { return r.cols }

    func (r *fakeRows) Close() error {
    	if !r.closed {
    		r.closed = true
    		r.f.openRows--
    	}
    	return nil
    }

    func (r *fakeRows) Next(dest []driver.Value) error {
    	if r.errAt > 0 && r.next+1 == r.errAt {
    		return errors.New("fake: connection lost while reading rows")
    	}
    	if r.next == len(r.data) {
    		return io.EOF
    	}
    	copy(dest, r.data[r.next])
    	r.next++
    	return nil
    }

    // leftovers fails the test if a result set or a connection is still held.
    func leftovers(t *testing.T, f *fakeDB, db *sql.DB) {
    	t.Helper()
    	if f.openRows != 0 || db.Stats().InUse != 0 {
    		t.Errorf("after OrdersWithItems returned: %d result sets open, %d connections in use; want 0 and 0 (is every rows closed on every path?)",
    			f.openRows, db.Stats().InUse)
    	}
    }

    // ---- tests ----

    func TestReturnsOrdersWithTheirItems(t *testing.T) {
    	f, db := newDB(t, 3)
    	got, err := OrdersWithItems(context.Background(), db, 7)
    	if err != nil {
    		t.Fatalf("OrdersWithItems: %v", err)
    	}
    	if len(got) != 3 {
    		t.Fatalf("got %d orders, want 3", len(got))
    	}
    	for i, o := range got {
    		id := int64(i + 1)
    		if o.ID != id || o.TotalCents != 1000+id || !slices.Equal(o.Items, f.items[id]) {
    			t.Errorf("order %d = %+v, want id %d, total %d, items %v", i, o, id, 1000+id, f.items[id])
    		}
    	}
    	leftovers(t, f, db)
    }

    func TestACustomerWithNoOrders(t *testing.T) {
    	f, db := newDB(t, 0)
    	got, err := OrdersWithItems(context.Background(), db, 7)
    	if err != nil || len(got) != 0 {
    		t.Errorf("OrdersWithItems for a customer with no orders = %v, %v; want no orders and no error", got, err)
    	}
    	leftovers(t, f, db)
    }

    func TestQueriesDoNotGrowWithTheNumberOfOrders(t *testing.T) {
    	f, db := newDB(t, 50)
    	if _, err := OrdersWithItems(context.Background(), db, 7); err != nil {
    		t.Fatalf("OrdersWithItems: %v", err)
    	}
    	if len(f.queries) > 2 {
    		t.Errorf("50 orders took %d queries (%q, ...); want at most 2, however many orders there are", len(f.queries), f.queries[:2])
    	}
    }

    func TestReleasesTheConnectionWhenAQueryFails(t *testing.T) {
    	f, db := newDB(t, 3)
    	f.failItems = true
    	if _, err := OrdersWithItems(context.Background(), db, 7); err == nil {
    		t.Error("the items query failed, but OrdersWithItems returned no error")
    	}
    	leftovers(t, f, db)
    }

    func TestReportsAFailureWhileReadingOrders(t *testing.T) {
    	f, db := newDB(t, 5)
    	f.ordersErrAt = 3
    	got, err := OrdersWithItems(context.Background(), db, 7)
    	if err == nil {
    		t.Errorf("reading the orders failed at row 3, but OrdersWithItems returned %d orders and no error (rows.Next stops on errors too)", len(got))
    	}
    	leftovers(t, f, db)
    }

    func TestReportsAFailureWhileReadingItems(t *testing.T) {
    	f, db := newDB(t, 5)
    	f.itemsErrAt = 2
    	got, err := OrdersWithItems(context.Background(), db, 7)
    	if err == nil {
    		t.Errorf("reading the items failed at row 2, but OrdersWithItems returned %d orders and no error", len(got))
    	}
    	leftovers(t, f, db)
    }

    func TestHonoursTheContext(t *testing.T) {
    	f, db := newDB(t, 3)
    	ctx, cancel := context.WithCancel(context.Background())
    	cancel()
    	if _, err := OrdersWithItems(ctx, db, 7); !errors.Is(err, context.Canceled) {
    		t.Errorf("OrdersWithItems with a cancelled context = %v, want an error matching context.Canceled", err)
    	}
    	leftovers(t, f, db)
    }
hints:
  - "Read all the orders first, closing their rows, and collect the ids. Then one query fetches every item, and a map from order id to position puts each item in its place."
  - "`defer rows.Close()` right after the error check covers every return. `rows.Next()` returning false means the end or an error: only `rows.Err()` tells you which."
  - "`db.QueryContext(ctx, ...)` is the variant that carries the caller's context."
```

```exercise
id: one-helper-for-transactions
title: "Make it idiomatic: one helper, one deferred rollback"
prompt: |
  `Transfer` and `Deposit` each begin a transaction, call `tx.Rollback()`
  by hand on every error path, and commit at the end. Every test passes:
  money moves all or nothing, an overdraft is refused, a failed commit is
  reported, and no transaction is left open. But each new error path is a
  new chance to forget a `Rollback`, and the next function will copy the
  pattern again.

  Refactor to the shape from this lesson: one helper that begins the
  transaction, defers its rollback immediately, runs a function you pass
  it, and commits if that function returns nil. `Transfer` and `Deposit`
  become a closure each, returning their errors.

  Done when the tests still pass and the checks are quiet: this exercise
  forbids calling `Rollback` more than once in your file, and calling it
  anywhere except in a `defer`.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"database/sql"
    	"errors"
    )

    var ErrInsufficientFunds = errors.New("insufficient funds")

    // The statements the accounts database understands.
    const (
    	QueryBalance = "SELECT balance FROM accounts WHERE id = $1 FOR UPDATE"
    	ExecAdd      = "UPDATE accounts SET balance = balance + $2 WHERE id = $1"
    	ExecRecord   = "INSERT INTO transfers (from_id, to_id, amount) VALUES ($1, $2, $3)"
    )

    // Transfer moves amount from one account to another and records it, all or
    // nothing.
    func Transfer(ctx context.Context, db *sql.DB, from, to, amount int64) error {
    	tx, err := db.BeginTx(ctx, nil)
    	if err != nil {
    		return err
    	}
    	var balance int64
    	if err := tx.QueryRowContext(ctx, QueryBalance, from).Scan(&balance); err != nil {
    		tx.Rollback()
    		return err
    	}
    	if balance < amount {
    		tx.Rollback()
    		return ErrInsufficientFunds
    	}
    	if _, err := tx.ExecContext(ctx, ExecAdd, from, -amount); err != nil {
    		tx.Rollback()
    		return err
    	}
    	if _, err := tx.ExecContext(ctx, ExecAdd, to, amount); err != nil {
    		tx.Rollback()
    		return err
    	}
    	if _, err := tx.ExecContext(ctx, ExecRecord, from, to, amount); err != nil {
    		tx.Rollback()
    		return err
    	}
    	return tx.Commit()
    }

    // Deposit adds amount to an account and records it as a transfer from
    // account 0, all or nothing.
    func Deposit(ctx context.Context, db *sql.DB, to, amount int64) error {
    	tx, err := db.BeginTx(ctx, nil)
    	if err != nil {
    		return err
    	}
    	if _, err := tx.ExecContext(ctx, ExecAdd, to, amount); err != nil {
    		tx.Rollback()
    		return err
    	}
    	if _, err := tx.ExecContext(ctx, ExecRecord, 0, to, amount); err != nil {
    		tx.Rollback()
    		return err
    	}
    	return tx.Commit()
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"database/sql"
    	"database/sql/driver"
    	"errors"
    	"fmt"
    	"io"
    	"maps"
    	"testing"
    )

    // ---- a fake accounts database behind a real *sql.DB ----

    type fakeDB struct {
    	balances   map[int64]int64 // committed state
    	transfers  int             // committed transfer records
    	openTx     int             // transactions begun and not yet finished
    	commits    int
    	rollbacks  int
    	failRecord bool // ExecRecord fails
    	failCommit bool // Commit fails
    }

    func newDB(t *testing.T) (*fakeDB, *sql.DB) {
    	f := &fakeDB{balances: map[int64]int64{1: 100, 2: 50}}
    	db := sql.OpenDB(f)
    	t.Cleanup(func() { db.Close() })
    	return f, db
    }

    func (f *fakeDB) Connect(context.Context) (driver.Conn, error) { return &fakeConn{f: f}, nil }
    func (f *fakeDB) Driver() driver.Driver                        { return fakeDriver{} }

    type fakeDriver struct{}

    func (fakeDriver) Open(string) (driver.Conn, error) { return nil, errors.New("fake: use sql.OpenDB") }

    type fakeConn struct {
    	f       *fakeDB
    	tx      *fakeTx
    	pending map[int64]int64
    }

    type fakeTx struct {
    	c         *fakeConn
    	transfers int
    }

    func (c *fakeConn) Prepare(string) (driver.Stmt, error) { return nil, errors.New("fake: no prepare") }
    func (c *fakeConn) Close() error                        { return nil }
    func (c *fakeConn) Begin() (driver.Tx, error) {
    	return c.BeginTx(context.Background(), driver.TxOptions{})
    }

    func (c *fakeConn) BeginTx(ctx context.Context, _ driver.TxOptions) (driver.Tx, error) {
    	if err := ctx.Err(); err != nil {
    		return nil, err
    	}
    	c.tx = &fakeTx{c: c}
    	c.pending = maps.Clone(c.f.balances)
    	c.f.openTx++
    	return c.tx, nil
    }

    func (t *fakeTx) Commit() error {
    	f := t.c.f
    	f.openTx--
    	if f.failCommit {
    		return errors.New("fake: could not serialize access")
    	}
    	f.balances, f.transfers = t.c.pending, f.transfers+t.transfers
    	f.commits++
    	return nil
    }

    func (t *fakeTx) Rollback() error {
    	t.c.f.openTx--
    	t.c.f.rollbacks++
    	return nil
    }

    func (c *fakeConn) ExecContext(ctx context.Context, query string, args []driver.NamedValue) (driver.Result, error) {
    	if c.tx == nil {
    		return nil, errors.New("fake: statements must run inside a transaction")
    	}
    	switch query {
    	case ExecAdd:
    		id, delta := args[0].Value.(int64), args[1].Value.(int64)
    		if _, ok := c.pending[id]; !ok {
    			return nil, fmt.Errorf("fake: no account %d", id)
    		}
    		c.pending[id] += delta
    	case ExecRecord:
    		if c.f.failRecord {
    			return nil, errors.New("fake: disk full")
    		}
    		c.tx.transfers++
    	default:
    		return nil, fmt.Errorf("fake: unknown statement %q", query)
    	}
    	return driver.RowsAffected(1), nil
    }

    func (c *fakeConn) QueryContext(ctx context.Context, query string, args []driver.NamedValue) (driver.Rows, error) {
    	if c.tx == nil || query != QueryBalance {
    		return nil, fmt.Errorf("fake: unknown query %q outside or inside a transaction", query)
    	}
    	b, ok := c.pending[args[0].Value.(int64)]
    	if !ok {
    		return &balanceRows{}, nil
    	}
    	return &balanceRows{v: []int64{b}}, nil
    }

    type balanceRows struct{ v []int64 }

    func (r *balanceRows) Columns() []string { return []string{"balance"} }
    func (r *balanceRows) Close() error      { return nil }
    func (r *balanceRows) Next(dest []driver.Value) error {
    	if len(r.v) == 0 {
    		return io.EOF
    	}
    	dest[0], r.v = r.v[0], r.v[1:]
    	return nil
    }

    // state checks the committed balances and transfer count, and that no
    // transaction was left open.
    func state(t *testing.T, f *fakeDB, db *sql.DB, b1, b2 int64, transfers int) {
    	t.Helper()
    	if f.balances[1] != b1 || f.balances[2] != b2 || f.transfers != transfers {
    		t.Errorf("committed state: balances %d and %d, %d transfers; want %d and %d, %d transfers",
    			f.balances[1], f.balances[2], f.transfers, b1, b2, transfers)
    	}
    	if f.openTx != 0 || db.Stats().InUse != 0 {
    		t.Errorf("%d transactions still open, %d connections in use; want 0 and 0", f.openTx, db.Stats().InUse)
    	}
    }

    // ---- tests ----

    func TestTransferMovesMoneyAndRecordsIt(t *testing.T) {
    	f, db := newDB(t)
    	if err := Transfer(context.Background(), db, 1, 2, 30); err != nil {
    		t.Fatalf("Transfer: %v", err)
    	}
    	state(t, f, db, 70, 80, 1)
    }

    func TestTransferRefusesAnOverdraft(t *testing.T) {
    	f, db := newDB(t)
    	if err := Transfer(context.Background(), db, 2, 1, 80); !errors.Is(err, ErrInsufficientFunds) {
    		t.Errorf("Transfer of 80 from a balance of 50 = %v, want ErrInsufficientFunds", err)
    	}
    	state(t, f, db, 100, 50, 0)
    }

    func TestTransferIsAllOrNothing(t *testing.T) {
    	f, db := newDB(t)
    	f.failRecord = true
    	if err := Transfer(context.Background(), db, 1, 2, 30); err == nil {
    		t.Error("recording the transfer failed, but Transfer returned no error")
    	}
    	state(t, f, db, 100, 50, 0)
    	if f.rollbacks != 1 {
    		t.Errorf("rollbacks = %d, want 1", f.rollbacks)
    	}
    }

    func TestTransferReportsAFailedCommit(t *testing.T) {
    	f, db := newDB(t)
    	f.failCommit = true
    	if err := Transfer(context.Background(), db, 1, 2, 30); err == nil {
    		t.Error("Commit failed, but Transfer returned no error")
    	}
    	state(t, f, db, 100, 50, 0)
    }

    func TestDeposit(t *testing.T) {
    	f, db := newDB(t)
    	if err := Deposit(context.Background(), db, 2, 25); err != nil {
    		t.Fatalf("Deposit: %v", err)
    	}
    	state(t, f, db, 100, 75, 1)
    }

    func TestDepositIsAllOrNothing(t *testing.T) {
    	f, db := newDB(t)
    	f.failRecord = true
    	if err := Deposit(context.Background(), db, 2, 25); err == nil {
    		t.Error("recording the deposit failed, but Deposit returned no error")
    	}
    	state(t, f, db, 100, 50, 0)
    }

    func TestNothingStartsWithACancelledContext(t *testing.T) {
    	f, db := newDB(t)
    	ctx, cancel := context.WithCancel(context.Background())
    	cancel()
    	if err := Transfer(ctx, db, 1, 2, 30); !errors.Is(err, context.Canceled) {
    		t.Errorf("Transfer with a cancelled context = %v, want an error matching context.Canceled", err)
    	}
    	state(t, f, db, 100, 50, 0)
    }
forbid:
  - pattern: '(?s)Rollback\(.*Rollback\('
    message: "Rollback appears more than once. One helper that begins, defers the rollback and commits should run every transaction in this file."
  - pattern: '(?m)^[ \t]*(?:[^d \t]|d[^e])[^\n]*\.Rollback\('
    message: "Roll back with a deferred call right after BeginTx, not on each error path: `defer tx.Rollback()` covers every return, and is a no-op after Commit."
hints:
  - "A signature to aim for: `func withTx(ctx context.Context, db *sql.DB, fn func(*sql.Tx) error) error`."
  - "After a successful `Commit`, a deferred `Rollback` does nothing and returns `sql.ErrTxDone`, so it is safe to defer unconditionally."
  - "Inside the closure, `return ErrInsufficientFunds` is enough: the helper's deferred rollback undoes whatever the closure did."
```

## Senior signals

- You treat `*sql.DB` and `pgxpool.Pool` as pools opened once, set every limit deliberately, and can do the `max_connections` arithmetic for the whole fleet.
- You export pool statistics and read `WaitCount` and `WaitDuration` as the early sign of a pool that is too small or leaking.
- Every query takes the request's context, every rows loop closes and checks `Err`, and you know there is no finalizer to save a forgotten `Close`.
- Transactions go through one helper with a deferred rollback; you choose isolation per transaction and retry 40001 only where the function is safe to repeat; nothing remote runs inside one.
- You use pgx natively for COPY, batches, LISTEN/NOTIFY and Postgres types, and do not justify it by benchmarks a round trip dwarfs.
- You prefer sqlc's checked SQL to an ORM on hot paths, know its limit with dynamic queries, and can say when an ORM is the reasonable choice.
- You spot an N+1 as a query in a loop, and fix it with a join, `= ANY($1)` or a batch, knowing the cost is round trips.
- You ship migrations forward only, once per deploy, as expand and contract.

## Check yourself

```quiz
- q: |-
    `firstOrderID` is called three times with `context.Background()`, then the program forces two garbage collections. How many connections does `db.Stats().InUse` report?

    ```go
    func firstOrderID(ctx context.Context, db *sql.DB) (int64, error) {
    	rows, err := db.QueryContext(ctx, "SELECT id FROM orders ORDER BY id")
    	if err != nil {
    		return 0, err
    	}
    	for rows.Next() {
    		var id int64
    		err := rows.Scan(&id)
    		return id, err // leaves the loop, and the rows, open
    	}
    	return 0, rows.Err()
    }
    ```
  options: ["`0`, because the collector closes unreachable rows", "`3`, one held by each unclosed result set", "`1`, because the pool reuses one leaked connection", "`0`, because database/sql closes rows after Scan"]
  answer: 1
  explanation: >-
    Each call leaves a result set open, and an open result set holds its connection. database/sql sets no finalizer on Rows, so garbage collection does not return them; measured, InUse stayed at 3 after two forced collections. Only cancelling the query's context, or Close, gives a connection back, and these contexts are never cancelled. defer rows.Close() right after the error check fixes every path.
- q: |-
    The query's tenth row fails with a division by zero. What does this function return?

    ```go
    func sumUntilError(ctx context.Context, db *sql.DB) (sum, n int, err error) {
    	rows, err := db.QueryContext(ctx, "SELECT 100 / (10 - i) FROM generate_series(1, 20) i")
    	if err != nil {
    		return 0, 0, err
    	}
    	defer rows.Close()
    	for rows.Next() {
    		var v int
    		if err := rows.Scan(&v); err != nil {
    			return 0, 0, err
    		}
    		sum += v
    		n++
    	}
    	return sum, n, nil
    }
    ```
  options: ["Zero values and the division-by-zero error", "The sum of all 20 rows, the failed one as 0", "It panics inside rows.Next", "The sum of the first 9 rows, and a nil error"]
  answer: 3
  explanation: >-
    rows.Next returns false both at the end of the results and when reading the next row fails; only rows.Err says which. Without the check the function returns a short, wrong result as if it were complete: measured, 281 over 9 rows with a nil error. The fix is `if err := rows.Err(); err != nil { return ... }` after the loop.
- q: |-
    What do these three lines print?

    ```go
    tx, _ := db.BeginTx(ctx, nil)
    fmt.Println("Commit:", tx.Commit())
    fmt.Println("Rollback after Commit:", tx.Rollback())
    ```
  options: ["`<nil>`, then an error saying the Tx is already done", "`<nil>`, then a panic, because the Tx is closed", "`<nil>`, then `<nil>`, and the commit is undone", "`<nil>`, then `<nil>`, and nothing happens"]
  answer: 0
  explanation: >-
    A Tx can be finished once. After Commit, Rollback does nothing and returns sql.ErrTxDone ("sql: transaction has already been committed or rolled back"), which is exactly why `defer tx.Rollback()` right after BeginTx is safe: on the success path it is a harmless no-op, and on every other path it rolls back. It never undoes a commit.
- q: |-
    A reviewer reads this repository method, called with up to 200 ids per request. What do they ask for?

    ```go
    func (r *Repo) Invoices(ctx context.Context, ids []int64) ([]Invoice, error) {
    	var out []Invoice
    	for _, id := range ids {
    		var inv Invoice
    		err := r.db.QueryRowContext(ctx,
    			"SELECT id, customer FROM invoices WHERE id = $1", id).Scan(&inv.ID, &inv.Customer)
    		if err != nil {
    			return nil, err
    		}
    		out = append(out, inv)
    	}
    	return out, nil
    }
    ```
  options: ["Run the queries in parallel goroutines to hide the latency", "A transaction around the loop, so the reads are consistent", "A prepared statement, so each query skips parsing", "One query with `WHERE id = ANY($1)` and the whole slice"]
  answer: 3
  explanation: >-
    This is an N+1: one round trip per id, about half a millisecond each on the lesson's machine, so 200 ids cost around 100 ms of waiting. One query with = ANY($1) and a []int64 does it in one round trip. Parallel goroutines take up to 200 pool connections at once, prepared statements save parsing but not round trips (pgx already caches them), and a transaction adds consistency, not speed.
- q: >-
    A service runs 12 replicas against a Postgres with max_connections set to 100. Each replica opens one *sql.DB with only the default settings. Which incident is waiting for the next traffic spike?
  options: ["Each replica keeps at most 2 connections, so requests queue inside the pool", "Idle connections are closed after 2 minutes, so every spike starts cold", "The pool retires every connection after an hour, causing a reconnect storm", "Replicas open a connection per concurrent query until Postgres refuses new clients"]
  answer: 3
  explanation: >-
    MaxOpenConns defaults to 0, unlimited, so under load each replica opens as many connections as it has concurrent queries; 12 replicas at 10 each already exceed 100, and Postgres answers "too many clients already" to every service sharing it. The default of 2 is MaxIdleConns, which causes churn, not queuing; there is no default idle time or lifetime in database/sql (pgxpool has both). Set MaxOpenConns from the fleet arithmetic.
```
