package exercise

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
)

var ErrInsufficientFunds = errors.New("insufficient funds")

// The statements the accounts database understands.
const (
	QueryBalance = "SELECT balance FROM accounts WHERE id = $1 FOR UPDATE"
	ExecAdd      = "UPDATE accounts SET balance = balance + $2 WHERE id = $1"
	ExecRecord   = "INSERT INTO transfers (from_id, to_id, amount) VALUES ($1, $2, $3)"
)

// withTx runs fn in a transaction: it commits when fn returns nil and rolls
// back on every other path, including a panic in fn.
func withTx(ctx context.Context, db *sql.DB, fn func(*sql.Tx) error) error {
	tx, err := db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("begin: %w", err)
	}
	defer tx.Rollback() // a no-op returning sql.ErrTxDone once Commit has run
	if err := fn(tx); err != nil {
		return err
	}
	return tx.Commit()
}

// Transfer moves amount from one account to another and records it, all or
// nothing.
func Transfer(ctx context.Context, db *sql.DB, from, to, amount int64) error {
	return withTx(ctx, db, func(tx *sql.Tx) error {
		var balance int64
		if err := tx.QueryRowContext(ctx, QueryBalance, from).Scan(&balance); err != nil {
			return fmt.Errorf("balance of %d: %w", from, err)
		}
		if balance < amount {
			return ErrInsufficientFunds
		}
		if _, err := tx.ExecContext(ctx, ExecAdd, from, -amount); err != nil {
			return err
		}
		if _, err := tx.ExecContext(ctx, ExecAdd, to, amount); err != nil {
			return err
		}
		_, err := tx.ExecContext(ctx, ExecRecord, from, to, amount)
		return err
	})
}

// Deposit adds amount to an account and records it as a transfer from
// account 0, all or nothing.
func Deposit(ctx context.Context, db *sql.DB, to, amount int64) error {
	return withTx(ctx, db, func(tx *sql.Tx) error {
		if _, err := tx.ExecContext(ctx, ExecAdd, to, amount); err != nil {
			return err
		}
		_, err := tx.ExecContext(ctx, ExecRecord, 0, to, amount)
		return err
	})
}
