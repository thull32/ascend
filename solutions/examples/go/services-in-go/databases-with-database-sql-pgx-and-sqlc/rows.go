// Command rows shows the two ways a rows loop goes wrong: leaving the loop
// early without Close, which holds a connection, and not checking Err, which
// turns a failed query into a short result.
package main

import (
	"context"
	"database/sql"
	"fmt"
	"os"
	"runtime"
	"time"

	_ "github.com/jackc/pgx/v5/stdlib"
)

func dsn() string {
	if s := os.Getenv("DATABASE_URL"); s != "" {
		return s
	}
	return "postgres://ascend:ascend@localhost:5433/lesson_go_db"
}

// firstOrderID returns the first order's id and forgets to close rows.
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

// sumUntilError adds up a column whose tenth row fails, without checking Err.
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

func main() {
	db, err := sql.Open("pgx", dsn())
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	defer db.Close()

	for range 3 {
		firstOrderID(context.Background(), db)
	}
	runtime.GC()
	runtime.GC()
	s := db.Stats()
	fmt.Printf("3 calls, no Close, after two GCs: in use=%d open=%d\n", s.InUse, s.OpenConnections)

	ctx, cancel := context.WithCancel(context.Background())
	firstOrderID(ctx, db)
	fmt.Printf("one more call with a cancellable context: in use=%d\n", db.Stats().InUse)
	cancel()
	time.Sleep(50 * time.Millisecond) // the rows' watcher goroutine closes them
	fmt.Printf("after cancel: in use=%d\n", db.Stats().InUse)

	sum, n, err := sumUntilError(context.Background(), db)
	fmt.Printf("without Err: sum=%d over %d rows, err=%v\n", sum, n, err)
}
