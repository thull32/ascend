// Command pgx uses pgx's native interface through pgxpool: rows collected
// into structs by column name, named arguments, a batch that sends 100
// queries in one round trip, and COPY against row-by-row INSERTs. It times
// the batch and the bulk load.
package main

import (
	"context"
	"fmt"
	"os"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

func dsn() string {
	if s := os.Getenv("DATABASE_URL"); s != "" {
		return s
	}
	return "postgres://ascend:ascend@localhost:5433/lesson_go_db"
}

func must(err error) {
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

type Order struct {
	ID         int64     `db:"id"`
	CustomerID int64     `db:"customer_id"`
	TotalCents int64     `db:"total_cents"`
	Note       *string   `db:"note"` // NULL becomes nil
	CreatedAt  time.Time `db:"created_at"`
}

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

// itemCounts sends one query per order, queued in a single batch: one
// network round trip instead of len(ids).
func itemCounts(ctx context.Context, pool *pgxpool.Pool, ids []int64) (map[int64]int, error) {
	batch := &pgx.Batch{}
	counts := make(map[int64]int, len(ids))
	for _, id := range ids {
		batch.Queue("SELECT count(*) FROM order_items WHERE order_id = $1", id).QueryRow(func(row pgx.Row) error {
			var n int
			err := row.Scan(&n)
			counts[id] = n
			return err
		})
	}
	return counts, pool.SendBatch(ctx, batch).Close()
}

func main() {
	ctx := context.Background()
	pool, err := newPool(ctx)
	must(err)
	defer pool.Close()

	orders, err := recentOrders(ctx, pool, 7, 3)
	must(err)
	for _, o := range orders {
		note := "<NULL>"
		if o.Note != nil {
			note = *o.Note
		}
		fmt.Printf("order %d: %d cents, note %s\n", o.ID, o.TotalCents, note)
	}

	ids, err := pgx.CollectRows(must2(pool.Query(ctx, "SELECT id FROM orders ORDER BY id")), pgx.RowTo[int64])
	must(err)
	itemCounts(ctx, pool, ids) // warm up
	start := time.Now()
	counts, err := itemCounts(ctx, pool, ids)
	must(err)
	fmt.Printf("batch: %d queries, one round trip, %v (order %d has %d items)\n",
		len(ids), time.Since(start).Round(10*time.Microsecond), ids[0], counts[ids[0]])

	conn, err := pool.Acquire(ctx) // a temp table lives on one connection
	must(err)
	defer conn.Release()
	_, err = conn.Exec(ctx, "CREATE TEMP TABLE IF NOT EXISTS bulk (n int, label text)")
	must(err)
	const n = 2000
	start = time.Now()
	for i := range n {
		_, err := conn.Exec(ctx, "INSERT INTO bulk VALUES ($1, $2)", i, fmt.Sprint("row ", i))
		must(err)
	}
	inserts := time.Since(start)
	rowsIn := make([][]any, n)
	for i := range rowsIn {
		rowsIn[i] = []any{i, fmt.Sprint("row ", i)}
	}
	start = time.Now()
	copied, err := conn.CopyFrom(ctx, pgx.Identifier{"bulk"}, []string{"n", "label"}, pgx.CopyFromRows(rowsIn))
	must(err)
	fmt.Printf("%d INSERTs: %v; COPY of %d rows: %v\n", n, inserts.Round(time.Millisecond), copied, time.Since(start).Round(100*time.Microsecond))
}

func must2[T any](v T, err error) T {
	must(err)
	return v
}
