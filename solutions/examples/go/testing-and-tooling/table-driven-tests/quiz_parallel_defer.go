package store

import (
	"errors"
	"testing"
)

type DB struct{ closed bool }

func openTestDB(t *testing.T) *DB { return &DB{} }

func (db *DB) Close() error { db.closed = true; return nil }

func (db *DB) Query(q string) error {
	if db.closed {
		return errors.New("sql: database is closed")
	}
	return nil
}

func TestQueries(t *testing.T) {
	db := openTestDB(t)
	defer db.Close()
	for _, q := range []string{"by-id", "by-email"} {
		t.Run(q, func(t *testing.T) {
			t.Parallel()
			if err := db.Query(q); err != nil {
				t.Errorf("Query(%q): %v", q, err)
			}
		})
	}
}
