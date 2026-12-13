package pgstore_test

import (
	"os"
	"testing"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"example.com/jobq/internal/pgstore"
	"example.com/jobq/internal/storetest"
	"example.com/jobq/migrations"
)

// TestStore runs the store contract against the database at
// JOBQ_TEST_DATABASE_URL, which it migrates. Jobs are left behind on queues of
// their own.
func TestStore(t *testing.T) {
	url := os.Getenv("JOBQ_TEST_DATABASE_URL")
	if url == "" {
		t.Skip("JOBQ_TEST_DATABASE_URL is not set")
	}
	pool, err := pgxpool.New(t.Context(), url)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(pool.Close)
	if err := migrations.Apply(t.Context(), pool); err != nil {
		t.Fatalf("migrations.Apply() error: %v", err)
	}
	if err := migrations.Apply(t.Context(), pool); err != nil {
		t.Fatalf("migrations.Apply() a second time: %v", err)
	}
	const backoff = 10 * time.Millisecond
	storetest.Run(t, pgstore.New(pool, pgstore.Config{BackoffBase: backoff, Timeout: 5 * time.Second}), backoff)
}
