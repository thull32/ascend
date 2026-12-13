// aux: measures what per-test isolation costs against a real Postgres (transaction rollback, TRUNCATE, CREATE DATABASE from a template)
package main

import (
	"context"
	"fmt"
	"log"
	"os"
	"time"

	"github.com/jackc/pgx/v5"
)

const schema = `
CREATE TABLE customers (id text PRIMARY KEY, email text UNIQUE NOT NULL);
CREATE TABLE subscriptions (
	id text PRIMARY KEY,
	customer_id text NOT NULL REFERENCES customers(id),
	cents bigint NOT NULL,
	renews_at timestamptz NOT NULL
);
CREATE INDEX ON subscriptions (renews_at);`

func must(err error) {
	if err != nil {
		log.Fatal(err)
	}
}

// measure runs f n times and returns the mean duration.
func measure(n int, f func(i int)) time.Duration {
	start := time.Now()
	for i := range n {
		f(i)
	}
	return time.Since(start) / time.Duration(n)
}

func main() {
	ctx := context.Background()
	admin, err := pgx.Connect(ctx, os.Getenv("DATABASE_URL"))
	must(err)
	defer admin.Close(ctx)

	_, err = admin.Exec(ctx, "CREATE DATABASE app_template")
	must(err)
	tmpl, err := pgx.Connect(ctx, os.Getenv("DATABASE_URL")+"/app_template")
	must(err)
	_, err = tmpl.Exec(ctx, schema)
	must(err)
	must(tmpl.Close(ctx))

	db, err := pgx.Connect(ctx, os.Getenv("DATABASE_URL")+"/app_template")
	must(err)
	defer db.Close(ctx)

	// Each strategy does a test's worth of work (two inserts) and then undoes it.
	rollback := measure(500, func(i int) {
		tx, err := db.Begin(ctx)
		must(err)
		_, err = tx.Exec(ctx, "INSERT INTO customers VALUES ($1, $2)", "cus", "a@example.com")
		must(err)
		_, err = tx.Exec(ctx, "INSERT INTO subscriptions VALUES ('sub', 'cus', 900, now())")
		must(err)
		var n int
		must(tx.QueryRow(ctx, "SELECT count(*) FROM subscriptions").Scan(&n))
		must(tx.Rollback(ctx))
	})

	truncate := measure(100, func(i int) {
		_, err := db.Exec(ctx, "INSERT INTO customers VALUES ('cus', 'a@example.com')")
		must(err)
		_, err = db.Exec(ctx, "INSERT INTO subscriptions VALUES ('sub', 'cus', 900, now())")
		must(err)
		_, err = db.Exec(ctx, "TRUNCATE subscriptions, customers")
		must(err)
	})
	must(db.Close(ctx))

	clone := measure(20, func(i int) {
		name := fmt.Sprintf("test_%d", i)
		_, err := admin.Exec(ctx, "CREATE DATABASE "+name+" TEMPLATE app_template")
		must(err)
		_, err = admin.Exec(ctx, "DROP DATABASE "+name)
		must(err)
	})

	fmt.Printf("transaction rolled back: %v per test\n", rollback.Round(time.Microsecond))
	fmt.Printf("TRUNCATE two tables:     %v per test\n", truncate.Round(time.Microsecond))
	fmt.Printf("database from template:  %v per test\n", clone.Round(time.Microsecond))
}
