// Command tx shows a withTx helper built on the defer-Rollback idiom, what
// Rollback returns after Commit, and the same read-then-write race under READ
// COMMITTED (a lost update) and REPEATABLE READ (a serialization failure,
// retried).
package main

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"os"

	"github.com/jackc/pgx/v5/pgconn"
	_ "github.com/jackc/pgx/v5/stdlib"
)

func dsn() string {
	if s := os.Getenv("DATABASE_URL"); s != "" {
		return s
	}
	return "postgres://ascend:ascend@localhost:5433/lesson_go_db"
}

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

// retry runs fn in a transaction and runs it again when Postgres reports a
// serialization failure (SQLSTATE 40001), up to attempts times.
func retry(ctx context.Context, db *sql.DB, opts *sql.TxOptions, attempts int, fn func(*sql.Tx) error) error {
	for i := 1; ; i++ {
		err := withTx(ctx, db, opts, fn)
		var pgErr *pgconn.PgError
		if errors.As(err, &pgErr) && pgErr.Code == "40001" && i < attempts {
			fmt.Printf("  attempt %d: %s (%s); retrying\n", i, pgErr.Message, pgErr.Code)
			continue
		}
		return err
	}
}

func balance(ctx context.Context, q interface {
	QueryRowContext(context.Context, string, ...any) *sql.Row
}, id int64) int64 {
	var b int64
	q.QueryRowContext(ctx, "SELECT balance FROM accounts WHERE id = $1", id).Scan(&b)
	return b
}

func main() {
	ctx := context.Background()
	db, err := sql.Open("pgx", dsn())
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	defer db.Close()
	db.ExecContext(ctx, "UPDATE accounts SET balance = 1000")

	tx, _ := db.BeginTx(ctx, nil)
	fmt.Println("Commit:", tx.Commit())
	fmt.Println("Rollback after Commit:", tx.Rollback())

	race(ctx, db, sql.LevelReadCommitted)
	race(ctx, db, sql.LevelRepeatableRead)
}

// race withdraws 100 and then 250 from account 1, the second transaction
// reading the balance before the first commits and writing after it.
func race(ctx context.Context, db *sql.DB, level sql.IsolationLevel) {
	db.ExecContext(ctx, "UPDATE accounts SET balance = 1000 WHERE id = 1")
	fmt.Println(level, "withdraw 100 and 250 from 1000:")
	opts := &sql.TxOptions{Isolation: level}
	firstRead := make(chan struct{})
	firstDone := make(chan struct{})
	go func() {
		<-firstRead
		withTx(ctx, db, opts, func(tx *sql.Tx) error {
			_, err := tx.ExecContext(ctx, "UPDATE accounts SET balance = balance - 100 WHERE id = 1")
			return err
		})
		close(firstDone)
	}()
	attempt := 0
	err := retry(ctx, db, opts, 3, func(tx *sql.Tx) error {
		attempt++
		b := balance(ctx, tx, 1)
		fmt.Printf("  attempt %d reads balance %d\n", attempt, b)
		if attempt == 1 {
			close(firstRead)
			<-firstDone
		}
		_, err := tx.ExecContext(ctx, "UPDATE accounts SET balance = $1 WHERE id = 1", b-250)
		return err
	})
	fmt.Println("  result:", err, "final balance:", balance(ctx, db, 1))
}
