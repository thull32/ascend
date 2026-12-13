// Package memstore keeps jobs in memory, behind one mutex. It is the store of
// milestone 2 and the fake that tests of the API and the worker run against.
// Nothing survives the process.
package memstore

import (
	"context"
	"encoding/json"
	"time"
	"uuid"

	"example.com/jobq/internal/job"
)

// Store is an in-memory job store, safe for concurrent use.
type Store struct {
	// TODO(milestone 2): a mutex, the jobs by id, the idempotency keys by
	// queue and key, the backoff base.
}

// New returns an empty store that backs failed jobs off from the given base.
func New(backoffBase time.Duration) *Store {
	panic("TODO(milestone 2)")
}

// Every method applies the rules of package job: the store finds the jobs,
// calls their methods, and keeps the results. Times are cut to microseconds,
// as Postgres keeps them, so that both stores return the same times.

func (s *Store) Enqueue(ctx context.Context, spec job.Spec) (job.Job, bool, error) {
	panic("TODO(milestone 2)")
}

func (s *Store) Get(ctx context.Context, id uuid.UUID) (job.Job, error) {
	panic("TODO(milestone 2)")
}

func (s *Store) Cancel(ctx context.Context, id uuid.UUID) (job.Job, error) {
	panic("TODO(milestone 2)")
}

func (s *Store) Claim(ctx context.Context, queue, worker string, limit int, lease time.Duration) (claimed, expired []job.Job, err error) {
	panic("TODO(milestone 2)")
}

func (s *Store) Heartbeat(ctx context.Context, id uuid.UUID, worker string, lease time.Duration) (job.Job, error) {
	panic("TODO(milestone 2)")
}

func (s *Store) Complete(ctx context.Context, id uuid.UUID, worker string, result json.RawMessage) (job.Job, error) {
	panic("TODO(milestone 2)")
}

func (s *Store) Fail(ctx context.Context, id uuid.UUID, worker, msg string, retry bool) (job.Job, error) {
	panic("TODO(milestone 2)")
}

func (s *Store) Stats(ctx context.Context, queue string) (job.Stats, error) {
	panic("TODO(milestone 2)")
}

func (s *Store) Ping(ctx context.Context) error {
	panic("TODO(milestone 2)")
}
