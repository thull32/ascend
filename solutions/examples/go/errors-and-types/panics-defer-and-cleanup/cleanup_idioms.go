// Package store collects the cleanup idioms the lesson lists: defer cancel,
// defer rows.Close with rows.Err, a Must for initialisation, and t.Cleanup.
package store

import (
	"context"
	"database/sql"
	"fmt"
	"regexp"
	"testing"
	"time"
)

// skuPattern is compiled once, at program start. A typo in the literal is a
// bug in this file, so MustCompile panics, before the first request is served.
var skuPattern = regexp.MustCompile(`^[A-Z]{2,4}-[0-9]{1,6}$`)

// Prices returns the price in cents of every valid SKU.
func Prices(ctx context.Context, db *sql.DB) (map[string]int, error) {
	ctx, cancel := context.WithTimeout(ctx, 2*time.Second)
	defer cancel() // releases the timer even when the query finishes early

	rows, err := db.QueryContext(ctx, "SELECT sku, cents FROM prices")
	if err != nil {
		return nil, fmt.Errorf("query prices: %w", err)
	}
	defer rows.Close() // frees the connection on every return below

	prices := make(map[string]int)
	for rows.Next() {
		var sku string
		var cents int
		if err := rows.Scan(&sku, &cents); err != nil {
			return nil, fmt.Errorf("scan price: %w", err)
		}
		if skuPattern.MatchString(sku) {
			prices[sku] = cents
		}
	}
	if err := rows.Err(); err != nil { // why the loop stopped: the end, or a failure
		return nil, fmt.Errorf("read prices: %w", err)
	}
	return prices, nil
}

// newTestDB opens a database for one test and closes it when the test ends.
func newTestDB(t *testing.T, driver, dsn string) *sql.DB {
	t.Helper()
	db, err := sql.Open(driver, dsn)
	if err != nil {
		t.Fatalf("open test database: %v", err)
	}
	t.Cleanup(func() { db.Close() })
	return db
}
