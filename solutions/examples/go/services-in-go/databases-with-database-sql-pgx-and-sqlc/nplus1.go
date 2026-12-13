// aux: times loading 100 orders with their items as N+1 queries, one JOIN, two queries with = ANY($1), and the same through pgx natively; the lesson shows the numbers
// Command nplus1 loads customer 7's 100 orders and their 300 items three
// ways through one warm *sql.DB and prints the median time of 20 runs each.
package main

import (
	"context"
	"database/sql"
	"fmt"
	"os"
	"slices"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
	_ "github.com/jackc/pgx/v5/stdlib"
)

func dsn() string {
	if s := os.Getenv("DATABASE_URL"); s != "" {
		return s
	}
	return "postgres://ascend:ascend@localhost:5433/lesson_go_db"
}

type Item struct {
	SKU string
	Qty int
}

type Order struct {
	ID    int64
	Items []Item
}

func must(err error) {
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func orders(ctx context.Context, db *sql.DB) []Order {
	rows, err := db.QueryContext(ctx, "SELECT id FROM orders WHERE customer_id = 7 ORDER BY id")
	must(err)
	defer rows.Close()
	var out []Order
	for rows.Next() {
		var o Order
		must(rows.Scan(&o.ID))
		out = append(out, o)
	}
	must(rows.Err())
	return out
}

func nPlusOne(ctx context.Context, db *sql.DB) (int, int) {
	list := orders(ctx, db)
	n := 0
	for i := range list {
		rows, err := db.QueryContext(ctx, "SELECT sku, qty FROM order_items WHERE order_id = $1 ORDER BY id", list[i].ID)
		must(err)
		for rows.Next() {
			var it Item
			must(rows.Scan(&it.SKU, &it.Qty))
			list[i].Items = append(list[i].Items, it)
			n++
		}
		must(rows.Err())
		rows.Close()
	}
	return 1 + len(list), n
}

func join(ctx context.Context, db *sql.DB) (int, int) {
	rows, err := db.QueryContext(ctx, `
		SELECT o.id, i.sku, i.qty FROM orders o JOIN order_items i ON i.order_id = o.id
		WHERE o.customer_id = 7 ORDER BY o.id, i.id`)
	must(err)
	defer rows.Close()
	var out []Order
	n := 0
	for rows.Next() {
		var id int64
		var it Item
		must(rows.Scan(&id, &it.SKU, &it.Qty))
		if len(out) == 0 || out[len(out)-1].ID != id {
			out = append(out, Order{ID: id})
		}
		out[len(out)-1].Items = append(out[len(out)-1].Items, it)
		n++
	}
	must(rows.Err())
	return 1, n
}

func anyArray(ctx context.Context, db *sql.DB) (int, int) {
	list := orders(ctx, db)
	ids := make([]int64, len(list))
	index := map[int64]int{}
	for i, o := range list {
		ids[i], index[o.ID] = o.ID, i
	}
	rows, err := db.QueryContext(ctx, "SELECT order_id, sku, qty FROM order_items WHERE order_id = ANY($1) ORDER BY order_id, id", ids)
	must(err)
	defer rows.Close()
	n := 0
	for rows.Next() {
		var id int64
		var it Item
		must(rows.Scan(&id, &it.SKU, &it.Qty))
		list[index[id]].Items = append(list[index[id]].Items, it)
		n++
	}
	must(rows.Err())
	return 2, n
}

// anyNative is anyArray through pgx's own interface instead of database/sql.
func anyNative(ctx context.Context, pool *pgxpool.Pool) (int, int) {
	rows, err := pool.Query(ctx, "SELECT id FROM orders WHERE customer_id = 7 ORDER BY id")
	must(err)
	ids, err := pgx.CollectRows(rows, pgx.RowTo[int64])
	must(err)
	list := make([]Order, len(ids))
	index := map[int64]int{}
	for i, id := range ids {
		list[i].ID, index[id] = id, i
	}
	rows, err = pool.Query(ctx, "SELECT order_id, sku, qty FROM order_items WHERE order_id = ANY($1) ORDER BY order_id, id", ids)
	must(err)
	defer rows.Close()
	n := 0
	for rows.Next() {
		var id int64
		var it Item
		must(rows.Scan(&id, &it.SKU, &it.Qty))
		list[index[id]].Items = append(list[index[id]].Items, it)
		n++
	}
	must(rows.Err())
	return 2, n
}

func main() {
	ctx := context.Background()
	db, err := sql.Open("pgx", dsn())
	must(err)
	defer db.Close()
	pool, err := pgxpool.New(ctx, dsn())
	must(err)
	defer pool.Close()
	for _, s := range []struct {
		name string
		f    func(context.Context, *sql.DB) (int, int)
	}{{"N+1", nPlusOne}, {"JOIN", join}, {"= ANY($1)", anyArray},
		{"pgx native", func(ctx context.Context, _ *sql.DB) (int, int) { return anyNative(ctx, pool) }}} {
		s.f(ctx, db) // warm up
		var times []time.Duration
		var queries, items int
		for range 20 {
			start := time.Now()
			queries, items = s.f(ctx, db)
			times = append(times, time.Since(start))
		}
		slices.Sort(times)
		fmt.Printf("%-10s %3d queries, %d items: median %v\n", s.name, queries, items, times[len(times)/2].Round(10*time.Microsecond))
	}
}
