// Command habit is the opening example: a repository function written the
// way a session-per-request ORM habit ports to database/sql. main calls it
// ten times and prints the server's connection count and the time per call,
// then does the same for the idiomatic version.
package main

import (
	"context"
	"database/sql"
	"fmt"
	"os"
	"time"

	_ "github.com/jackc/pgx/v5/stdlib" // registers the "pgx" driver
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

func dsn() string {
	if s := os.Getenv("DATABASE_URL"); s != "" {
		return s
	}
	return "postgres://ascend:ascend@localhost:5433/lesson_go_db"
}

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

func itemsFor(db *sql.DB, orderID int64) ([]Item, error) {
	rows, err := db.Query("SELECT sku, qty FROM order_items WHERE order_id = $1 ORDER BY id", orderID)
	if err != nil {
		return nil, err
	}
	var items []Item
	for rows.Next() {
		var it Item
		rows.Scan(&it.SKU, &it.Qty)
		items = append(items, it)
	}
	return items, nil
}

// OrdersWithItems is the idiomatic version: the pool is opened once and
// passed in, every call takes a context, rows are closed and their error
// checked, and the items for every order come back in one query.
func OrdersWithItems(ctx context.Context, db *sql.DB, customerID int64) ([]Order, error) {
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

	items, err := db.QueryContext(ctx,
		"SELECT order_id, sku, qty FROM order_items WHERE order_id = ANY($1) ORDER BY order_id, id", ids)
	if err != nil {
		return nil, fmt.Errorf("query items: %w", err)
	}
	defer items.Close()
	for items.Next() {
		var orderID int64
		var it Item
		if err := items.Scan(&orderID, &it.SKU, &it.Qty); err != nil {
			return nil, fmt.Errorf("scan item: %w", err)
		}
		o := &orders[index[orderID]]
		o.Items = append(o.Items, it)
	}
	if err := items.Err(); err != nil {
		return nil, fmt.Errorf("read items: %w", err)
	}
	return orders, nil
}

func serverConnections(admin *sql.DB) int {
	var n int
	admin.QueryRow("SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND pid <> pg_backend_pid()").Scan(&n)
	return n
}

func main() {
	admin, err := sql.Open("pgx", dsn())
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	defer admin.Close()
	admin.SetMaxOpenConns(1)

	start := time.Now()
	for i := 1; i <= 10; i++ {
		orders, err := ordersWithItems(7)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		if i == 1 || i == 5 || i == 10 {
			fmt.Printf("habit, call %2d: %d orders, %d connections open on the server\n", i, len(orders), serverConnections(admin))
		}
	}
	fmt.Printf("habit: %v per call\n", (time.Since(start) / 10).Round(time.Microsecond))

	db, err := sql.Open("pgx", dsn())
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	defer db.Close()
	ctx := context.Background()
	OrdersWithItems(ctx, db, 7) // warm the pool
	start = time.Now()
	for i := 1; i <= 10; i++ {
		orders, err := OrdersWithItems(ctx, db, 7)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		if i == 10 {
			fmt.Printf("idiom, call %2d: %d orders, %d items in order 1\n", i, len(orders), len(orders[0].Items))
		}
	}
	fmt.Printf("idiom: %v per call, pool %+v\n", (time.Since(start) / 10).Round(time.Microsecond), db.Stats())
}
