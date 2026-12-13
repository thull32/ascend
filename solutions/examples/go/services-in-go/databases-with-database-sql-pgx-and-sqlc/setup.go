// aux: creates and seeds the tables every other program in this directory queries (the lesson's "Try it locally" runs it first)
// Command setup drops and recreates the lesson's tables in the database named
// by DATABASE_URL and seeds one customer with 100 orders of 3 items each.
package main

import (
	"context"
	"fmt"
	"os"

	"github.com/jackc/pgx/v5"
)

const schema = `
DROP TABLE IF EXISTS order_items, orders, accounts, transfers;
CREATE TABLE orders (
	id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
	customer_id bigint NOT NULL,
	total_cents bigint NOT NULL,
	note        text,
	created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON orders (customer_id);
CREATE TABLE order_items (
	id       bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
	order_id bigint NOT NULL REFERENCES orders (id),
	sku      text NOT NULL,
	qty      int NOT NULL
);
CREATE INDEX ON order_items (order_id);
CREATE TABLE accounts (
	id      bigint PRIMARY KEY,
	balance bigint NOT NULL CHECK (balance >= 0)
);
CREATE TABLE transfers (
	id      bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
	from_id bigint NOT NULL,
	to_id   bigint NOT NULL,
	amount  bigint NOT NULL
);
INSERT INTO accounts VALUES (1, 1000), (2, 1000);
INSERT INTO orders (customer_id, total_cents, note)
	SELECT 7, 1000 + i, CASE WHEN i % 10 = 0 THEN NULL ELSE 'order ' || i END
	FROM generate_series(1, 100) i;
INSERT INTO order_items (order_id, sku, qty)
	SELECT o.id, 'SKU-' || o.id || '-' || n, n FROM orders o, generate_series(1, 3) n;
`

func dsn() string {
	if s := os.Getenv("DATABASE_URL"); s != "" {
		return s
	}
	return "postgres://ascend:ascend@localhost:5433/lesson_go_db"
}

func main() {
	ctx := context.Background()
	conn, err := pgx.Connect(ctx, dsn())
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	defer conn.Close(ctx)
	if _, err := conn.Exec(ctx, schema); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	var orders, items int
	conn.QueryRow(ctx, "SELECT (SELECT count(*) FROM orders), (SELECT count(*) FROM order_items)").Scan(&orders, &items)
	fmt.Printf("seeded %d orders and %d items\n", orders, items)
}
