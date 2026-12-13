// Package memstore keeps jobs in memory, behind one mutex. It is the store of
// milestone 2 and the fake that tests of the API and the worker run against.
// Nothing survives the process.
package memstore

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"slices"
	"sync"
	"time"
	"uuid"

	"example.com/jobq/internal/job"
)

// Store is an in-memory job store, safe for concurrent use.
type Store struct {
	backoff time.Duration // the base of job.Backoff

	mu   sync.Mutex
	jobs map[uuid.UUID]*job.Job
	keys map[idempotencyKey]keyRecord
}

type idempotencyKey struct{ queue, key string }

type keyRecord struct {
	fingerprint []byte
	id          uuid.UUID
}

// New returns an empty store that backs failed jobs off from the given base.
func New(backoffBase time.Duration) *Store {
	return &Store{
		backoff: backoffBase,
		jobs:    make(map[uuid.UUID]*job.Job),
		keys:    make(map[idempotencyKey]keyRecord),
	}
}

// now reads the clock at the precision Postgres keeps, so that the two stores
// return the same times.
func now() time.Time {
	return time.Now().UTC().Truncate(time.Microsecond)
}

func (s *Store) Enqueue(_ context.Context, spec job.Spec) (job.Job, bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	k := idempotencyKey{spec.Queue, spec.IdempotencyKey}
	if spec.IdempotencyKey != "" {
		if rec, ok := s.keys[k]; ok {
			if !bytes.Equal(rec.fingerprint, spec.Fingerprint) {
				return job.Job{}, false, job.ErrIdempotencyConflict
			}
			return *s.jobs[rec.id], false, nil
		}
	}
	// Copy what the caller could still change.
	spec.Payload = bytes.Clone(spec.Payload)
	j := job.New(uuid.NewV7(), spec, now())
	s.jobs[j.ID] = &j
	if spec.IdempotencyKey != "" {
		s.keys[k] = keyRecord{fingerprint: bytes.Clone(spec.Fingerprint), id: j.ID}
	}
	return j, true, nil
}

func (s *Store) Get(_ context.Context, id uuid.UUID) (job.Job, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	j, ok := s.jobs[id]
	if !ok {
		return job.Job{}, notFound(id)
	}
	return *j, nil
}

func (s *Store) Cancel(_ context.Context, id uuid.UUID) (job.Job, error) {
	return s.update(id, func(j *job.Job, now time.Time) error {
		return j.Cancel(now)
	})
}

func (s *Store) Claim(_ context.Context, queue, worker string, limit int, lease time.Duration) (claimed, expired []job.Job, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	now := now()
	var ready []*job.Job
	for _, j := range s.jobs {
		if j.Queue != queue {
			continue
		}
		switch {
		case j.LeaseExpired(now) && !j.AttemptsLeft():
			j.Expire(now)
			expired = append(expired, *j)
		case j.Ready(now):
			ready = append(ready, j)
		}
	}
	slices.SortFunc(ready, func(a, b *job.Job) int { return job.ClaimOrder(*a, *b) })
	for _, j := range ready[:min(limit, len(ready))] {
		j.Claim(worker, lease, now)
		claimed = append(claimed, *j)
	}
	return claimed, expired, nil
}

func (s *Store) Heartbeat(_ context.Context, id uuid.UUID, worker string, lease time.Duration) (job.Job, error) {
	return s.update(id, func(j *job.Job, now time.Time) error {
		return j.Heartbeat(worker, lease, now)
	})
}

func (s *Store) Complete(_ context.Context, id uuid.UUID, worker string, result json.RawMessage) (job.Job, error) {
	result = bytes.Clone(result)
	return s.update(id, func(j *job.Job, now time.Time) error {
		return j.Complete(worker, result, now)
	})
}

func (s *Store) Fail(_ context.Context, id uuid.UUID, worker, msg string, retry bool) (job.Job, error) {
	return s.update(id, func(j *job.Job, now time.Time) error {
		return j.Fail(worker, msg, retry, s.backoff, now)
	})
}

// update applies a transition to job id. The transition leaves the job as it
// was when it returns an error, so a refused one changes nothing.
func (s *Store) update(id uuid.UUID, transition func(*job.Job, time.Time) error) (job.Job, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	j, ok := s.jobs[id]
	if !ok {
		return job.Job{}, notFound(id)
	}
	if err := transition(j, now()); err != nil {
		return job.Job{}, err
	}
	return *j, nil
}

func (s *Store) Stats(_ context.Context, queue string) (job.Stats, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	var st job.Stats
	for _, j := range s.jobs {
		if j.Queue == queue {
			st.Add(j.State, 1)
		}
	}
	return st, nil
}

// Ping reports nil: memory is always there.
func (s *Store) Ping(context.Context) error {
	return nil
}

func notFound(id uuid.UUID) error {
	return fmt.Errorf("%w: %s", job.ErrNotFound, id)
}
