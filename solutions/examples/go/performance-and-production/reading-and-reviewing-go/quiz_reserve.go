// Package inventory holds the code of a quiz question: a reservation that
// checks stock and then writes it.
package inventory

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
)

// ErrOutOfStock is returned when there is not enough stock to reserve.
var ErrOutOfStock = errors.New("inventory: out of stock")

// Store keeps stock levels.
type Store struct {
	db *sql.DB
}

// Stock returns the units of sku in stock.
func (s *Store) Stock(ctx context.Context, sku string) (int, error) {
	var n int
	err := s.db.QueryRowContext(ctx, `SELECT n FROM stock WHERE sku = $1`, sku).Scan(&n)
	return n, err
}

func (s *Store) Reserve(ctx context.Context, sku string, qty int) error {
	stock, err := s.Stock(ctx, sku)
	if err != nil {
		return fmt.Errorf("Reserve failed: %v", err)
	}
	if stock < qty {
		return ErrOutOfStock
	}
	_, err = s.db.ExecContext(ctx, `UPDATE stock SET n = $1 WHERE sku = $2`, stock-qty, sku)
	return err
}
