// Command pool runs the same burst of 30 concurrent 50 ms queries through a
// *sql.DB with the default settings and with configured limits, twice each,
// and prints the pool's statistics after each burst.
package main

import (
	"context"
	"database/sql"
	"fmt"
	"os"
	"sync"
	"time"

	_ "github.com/jackc/pgx/v5/stdlib"
)

func dsn() string {
	if s := os.Getenv("DATABASE_URL"); s != "" {
		return s
	}
	return "postgres://ascend:ascend@localhost:5433/lesson_go_db"
}

func burst(ctx context.Context, db *sql.DB, n int) time.Duration {
	start := time.Now()
	var wg sync.WaitGroup
	for range n {
		wg.Go(func() {
			if _, err := db.ExecContext(ctx, "SELECT pg_sleep(0.05)"); err != nil {
				fmt.Fprintln(os.Stderr, err)
			}
		})
	}
	wg.Wait()
	return time.Since(start)
}

func openPool(configure func(*sql.DB)) *sql.DB {
	db, err := sql.Open("pgx", dsn())
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	configure(db)
	return db
}

func report(name string, db *sql.DB, took time.Duration) {
	s := db.Stats()
	fmt.Printf("%-9s %4dms  open=%-2d idle=%-2d waited=%-2d for %-6v closed as idle surplus=%d\n",
		name, took.Milliseconds(), s.OpenConnections, s.Idle, s.WaitCount, s.WaitDuration.Round(time.Millisecond), s.MaxIdleClosed)
}

// pings runs n sequential queries and returns the mean time per query.
func pings(ctx context.Context, db *sql.DB, n int) time.Duration {
	start := time.Now()
	for range n {
		if _, err := db.ExecContext(ctx, "SELECT 1"); err != nil {
			fmt.Fprintln(os.Stderr, err)
		}
	}
	return time.Since(start) / time.Duration(n)
}

func main() {
	ctx := context.Background()

	noIdle := openPool(func(db *sql.DB) { db.SetMaxIdleConns(-1) }) // every query dials
	defer noIdle.Close()
	warm := openPool(func(*sql.DB) {})
	defer warm.Close()
	pings(ctx, warm, 1)
	fmt.Printf("SELECT 1 on a new connection: %v, on a pooled one: %v\n",
		pings(ctx, noIdle, 50).Round(time.Microsecond), pings(ctx, warm, 50).Round(time.Microsecond))

	defaults := openPool(func(*sql.DB) {})
	defer defaults.Close()

	limited := openPool(func(db *sql.DB) {
		db.SetMaxOpenConns(10)
		db.SetMaxIdleConns(10)
		db.SetConnMaxLifetime(30 * time.Minute)
		db.SetConnMaxIdleTime(5 * time.Minute)
	})
	defer limited.Close()

	for round := 1; round <= 2; round++ {
		report(fmt.Sprintf("default %d", round), defaults, burst(ctx, defaults, 30))
		report(fmt.Sprintf("limited %d", round), limited, burst(ctx, limited, 30))
	}
}
