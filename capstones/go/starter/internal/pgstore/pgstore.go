// Package pgstore keeps jobs in Postgres.
//
// Every operation that changes a job locks its row, applies the transition
// from package job in Go, and writes the row back, in one transaction. The
// rules therefore live in one place, and the SQL only finds, locks and saves
// rows. A claim locks its rows with FOR UPDATE SKIP LOCKED, so concurrent
// claims take different jobs without waiting for each other.
package pgstore

import (
	"context"
	"encoding/json"
	"time"
	"uuid"

	"github.com/jackc/pgx/v5/pgxpool"

	"example.com/jobq/internal/job"
)

// Store is a job store on a Postgres database whose schema package
// migrations has brought up to date. It is safe for concurrent use.
type Store struct {
	// TODO(milestone 3)
}

// Config tunes a Store.
type Config struct {
	BackoffBase time.Duration // the base of job.Backoff
	Timeout     time.Duration // the most any one operation may take, waiting for a connection included
}

// New returns a store that keeps jobs in the database behind pool.
func New(pool *pgxpool.Pool, cfg Config) *Store {
	panic("TODO(milestone 3)")
}

// Every method runs under cfg.Timeout. Idempotency must hold under
// concurrency: of two simultaneous enqueues with one key, one inserts and the
// other finds its job (INSERT ... ON CONFLICT DO NOTHING).

func (s *Store) Enqueue(ctx context.Context, spec job.Spec) (job.Job, bool, error) {
	panic("TODO(milestone 3)")
}

func (s *Store) Get(ctx context.Context, id uuid.UUID) (job.Job, error) {
	panic("TODO(milestone 3)")
}

func (s *Store) Cancel(ctx context.Context, id uuid.UUID) (job.Job, error) {
	panic("TODO(milestone 3)")
}

func (s *Store) Claim(ctx context.Context, queue, worker string, limit int, lease time.Duration) (claimed, expired []job.Job, err error) {
	panic("TODO(milestone 3)")
}

func (s *Store) Heartbeat(ctx context.Context, id uuid.UUID, worker string, lease time.Duration) (job.Job, error) {
	panic("TODO(milestone 3)")
}

func (s *Store) Complete(ctx context.Context, id uuid.UUID, worker string, result json.RawMessage) (job.Job, error) {
	panic("TODO(milestone 3)")
}

func (s *Store) Fail(ctx context.Context, id uuid.UUID, worker, msg string, retry bool) (job.Job, error) {
	panic("TODO(milestone 3)")
}

func (s *Store) Stats(ctx context.Context, queue string) (job.Stats, error) {
	panic("TODO(milestone 3)")
}

// Ping checks that the database answers.
func (s *Store) Ping(ctx context.Context) error {
	panic("TODO(milestone 3)")
}
