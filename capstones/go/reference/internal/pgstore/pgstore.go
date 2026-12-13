// Package pgstore keeps jobs in Postgres.
//
// Every operation that changes a job locks its row, applies the transition
// from package job in Go, and writes the row back, in one transaction. The
// rules therefore live in one place, and the SQL only finds, locks and saves
// rows. A claim locks its rows with FOR UPDATE SKIP LOCKED, so concurrent
// claims take different jobs without waiting for each other.
package pgstore

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"time"
	"uuid"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"

	"example.com/jobq/internal/job"
)

// Store is a job store on a Postgres database whose schema package
// migrations has brought up to date. It is safe for concurrent use.
type Store struct {
	pool    *pgxpool.Pool
	backoff time.Duration
	timeout time.Duration
}

// Config tunes a Store.
type Config struct {
	BackoffBase time.Duration // the base of job.Backoff
	Timeout     time.Duration // the most any one operation may take, waiting for a connection included
}

// New returns a store that keeps jobs in the database behind pool.
func New(pool *pgxpool.Pool, cfg Config) *Store {
	return &Store{pool: pool, backoff: cfg.BackoffBase, timeout: cfg.Timeout}
}

// columns lists a job's columns in the order scanJob reads them.
const columns = `id, queue, state, payload, result, last_error, attempt, max_attempts, priority,
	run_at, lease_expires_at, worker, created_at, updated_at`

// now reads the clock for one operation. Postgres keeps microseconds, so
// that is all a time is given: what the store returns is then what it stored.
// The server's clock rather than the database's is used so that the stores
// agree, and so that a whole operation sees one time.
func now() time.Time {
	return time.Now().UTC().Truncate(time.Microsecond)
}

func (s *Store) Enqueue(ctx context.Context, spec job.Spec) (job.Job, bool, error) {
	ctx, cancel := context.WithTimeout(ctx, s.timeout)
	defer cancel()
	j := job.New(uuid.NewV7(), spec, now())
	var key *string
	if spec.IdempotencyKey != "" {
		key = &spec.IdempotencyKey
	}
	// With a key already taken, the insert does nothing (after waiting for
	// a concurrent insert of the key to commit or roll back) and returns no
	// row: the job is then the one holding the key.
	rows, _ := s.pool.Query(ctx, `
		INSERT INTO jobs (`+columns+`, idempotency_key, fingerprint)
		VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
		ON CONFLICT (queue, idempotency_key) DO NOTHING
		RETURNING `+columns,
		append(values(&j), key, spec.Fingerprint)...)
	inserted, err := pgx.CollectRows(rows, scanJob)
	if err != nil {
		return job.Job{}, false, fmt.Errorf("inserting a job: %w", invalidJSON(err))
	}
	if len(inserted) == 1 {
		return inserted[0], true, nil
	}

	var fingerprint []byte
	existing, err := scan(s.pool.QueryRow(ctx,
		`SELECT `+columns+`, fingerprint FROM jobs WHERE queue = $1 AND idempotency_key = $2`,
		spec.Queue, spec.IdempotencyKey), &fingerprint)
	if err != nil {
		return job.Job{}, false, fmt.Errorf("reading the job of idempotency key %q: %w", spec.IdempotencyKey, err)
	}
	if !bytes.Equal(fingerprint, spec.Fingerprint) {
		return job.Job{}, false, job.ErrIdempotencyConflict
	}
	return existing, false, nil
}

func (s *Store) Get(ctx context.Context, id uuid.UUID) (job.Job, error) {
	ctx, cancel := context.WithTimeout(ctx, s.timeout)
	defer cancel()
	rows, _ := s.pool.Query(ctx, `SELECT `+columns+` FROM jobs WHERE id = $1`, id)
	j, err := pgx.CollectExactlyOneRow(rows, scanJob)
	if errors.Is(err, pgx.ErrNoRows) {
		return job.Job{}, notFound(id)
	}
	if err != nil {
		return job.Job{}, fmt.Errorf("reading job %s: %w", id, err)
	}
	return j, nil
}

func (s *Store) Cancel(ctx context.Context, id uuid.UUID) (job.Job, error) {
	return s.update(ctx, id, func(j *job.Job, now time.Time) error {
		return j.Cancel(now)
	})
}

func (s *Store) Heartbeat(ctx context.Context, id uuid.UUID, worker string, lease time.Duration) (job.Job, error) {
	return s.update(ctx, id, func(j *job.Job, now time.Time) error {
		return j.Heartbeat(worker, lease, now)
	})
}

func (s *Store) Complete(ctx context.Context, id uuid.UUID, worker string, result json.RawMessage) (job.Job, error) {
	return s.update(ctx, id, func(j *job.Job, now time.Time) error {
		return j.Complete(worker, result, now)
	})
}

func (s *Store) Fail(ctx context.Context, id uuid.UUID, worker, msg string, retry bool) (job.Job, error) {
	return s.update(ctx, id, func(j *job.Job, now time.Time) error {
		return j.Fail(worker, msg, retry, s.backoff, now)
	})
}

// update applies a transition to job id under a row lock. Only one worker
// holds a job, so the lock is never contended for long.
func (s *Store) update(ctx context.Context, id uuid.UUID, transition func(*job.Job, time.Time) error) (job.Job, error) {
	ctx, cancel := context.WithTimeout(ctx, s.timeout)
	defer cancel()
	var j job.Job
	err := pgx.BeginFunc(ctx, s.pool, func(tx pgx.Tx) error {
		rows, _ := tx.Query(ctx, `SELECT `+columns+` FROM jobs WHERE id = $1 FOR UPDATE`, id)
		var err error
		j, err = pgx.CollectExactlyOneRow(rows, scanJob)
		if errors.Is(err, pgx.ErrNoRows) {
			return notFound(id)
		}
		if err != nil {
			return fmt.Errorf("locking job %s: %w", id, err)
		}
		if err := transition(&j, now()); err != nil {
			return err // nothing to write: the transition refused
		}
		return save(ctx, tx, j)
	})
	if err != nil {
		return job.Job{}, err
	}
	return j, nil
}

func (s *Store) Claim(ctx context.Context, queue, worker string, limit int, lease time.Duration) (claimed, expired []job.Job, err error) {
	ctx, cancel := context.WithTimeout(ctx, s.timeout)
	defer cancel()
	now := now()
	err = pgx.BeginFunc(ctx, s.pool, func(tx pgx.Tx) error {
		rows, _ := tx.Query(ctx, `
			SELECT `+columns+` FROM jobs
			WHERE queue = $1 AND state = 'running' AND lease_expires_at <= $2 AND attempt >= max_attempts
			FOR UPDATE SKIP LOCKED`,
			queue, now)
		var err error
		if expired, err = pgx.CollectRows(rows, scanJob); err != nil {
			return fmt.Errorf("finding expired jobs: %w", err)
		}
		rows, _ = tx.Query(ctx, `
			SELECT `+columns+` FROM jobs
			WHERE queue = $1
			  AND (   (state = 'queued' AND run_at <= $2)
			       OR (state = 'running' AND lease_expires_at <= $2 AND attempt < max_attempts))
			ORDER BY priority DESC, run_at, created_at, id
			LIMIT $3
			FOR UPDATE SKIP LOCKED`,
			queue, now, limit)
		if claimed, err = pgx.CollectRows(rows, scanJob); err != nil {
			return fmt.Errorf("finding ready jobs: %w", err)
		}

		batch := &pgx.Batch{}
		for i := range expired {
			expired[i].Expire(now)
			queueSave(batch, expired[i])
		}
		for i := range claimed {
			claimed[i].Claim(worker, lease, now)
			queueSave(batch, claimed[i])
		}
		if batch.Len() == 0 {
			return nil
		}
		if err := tx.SendBatch(ctx, batch).Close(); err != nil {
			return fmt.Errorf("saving claimed jobs: %w", err)
		}
		return nil
	})
	if err != nil {
		return nil, nil, fmt.Errorf("claiming from queue %q: %w", queue, err)
	}
	return claimed, expired, nil
}

func (s *Store) Stats(ctx context.Context, queue string) (job.Stats, error) {
	ctx, cancel := context.WithTimeout(ctx, s.timeout)
	defer cancel()
	rows, _ := s.pool.Query(ctx, `SELECT state, count(*) FROM jobs WHERE queue = $1 GROUP BY state`, queue)
	var st job.Stats
	var state job.State
	var n int
	_, err := pgx.ForEachRow(rows, []any{&state, &n}, func() error {
		st.Add(state, n)
		return nil
	})
	if err != nil {
		return job.Stats{}, fmt.Errorf("counting jobs on queue %q: %w", queue, err)
	}
	return st, nil
}

// Ping checks that the database answers.
func (s *Store) Ping(ctx context.Context) error {
	ctx, cancel := context.WithTimeout(ctx, s.timeout)
	defer cancel()
	return s.pool.Ping(ctx)
}

const saveSQL = `
	UPDATE jobs SET state = $2, result = $3, last_error = $4, attempt = $5, run_at = $6,
		lease_expires_at = $7, worker = $8, updated_at = $9
	WHERE id = $1`

// saveArgs returns the arguments of saveSQL: what a transition can change.
func saveArgs(j job.Job) []any {
	return []any{j.ID, j.State, nullJSON(j.Result), nullString(j.LastError), j.Attempt, j.RunAt,
		nullTime(j.LeaseExpiresAt), nullString(j.Worker), j.UpdatedAt}
}

func save(ctx context.Context, tx pgx.Tx, j job.Job) error {
	if _, err := tx.Exec(ctx, saveSQL, saveArgs(j)...); err != nil {
		return fmt.Errorf("saving job %s: %w", j.ID, invalidJSON(err))
	}
	return nil
}

func queueSave(b *pgx.Batch, j job.Job) {
	b.Queue(saveSQL, saveArgs(j)...)
}

// values returns the arguments that insert j, in the order of columns.
func values(j *job.Job) []any {
	return []any{j.ID, j.Queue, j.State, j.Payload, nullJSON(j.Result), nullString(j.LastError),
		j.Attempt, j.MaxAttempts, j.Priority, j.RunAt, nullTime(j.LeaseExpiresAt), nullString(j.Worker),
		j.CreatedAt, j.UpdatedAt}
}

func scanJob(row pgx.CollectableRow) (job.Job, error) {
	return scan(row)
}

// scan reads a row of columns into a job, and the columns after them, if
// any, into extra.
func scan(row pgx.Row, extra ...any) (job.Job, error) {
	var (
		j                 job.Job
		lastError, worker *string
		leaseExpiresAt    *time.Time
	)
	dst := append([]any{&j.ID, &j.Queue, &j.State, &j.Payload, &j.Result, &lastError,
		&j.Attempt, &j.MaxAttempts, &j.Priority, &j.RunAt, &leaseExpiresAt, &worker,
		&j.CreatedAt, &j.UpdatedAt}, extra...)
	if err := row.Scan(dst...); err != nil {
		return job.Job{}, err
	}
	if lastError != nil {
		j.LastError = *lastError
	}
	if worker != nil {
		j.Worker = *worker
	}
	if leaseExpiresAt != nil {
		j.LeaseExpiresAt = leaseExpiresAt.UTC()
	}
	// Postgres returns times in the connection's time zone.
	j.RunAt, j.CreatedAt, j.UpdatedAt = j.RunAt.UTC(), j.CreatedAt.UTC(), j.UpdatedAt.UTC()
	return j, nil
}

func nullString(s string) *string {
	if s == "" {
		return nil
	}
	return &s
}

func nullTime(t time.Time) *time.Time {
	if t.IsZero() {
		return nil
	}
	return &t
}

// nullJSON passes a nil document as SQL NULL rather than JSON null.
func nullJSON(doc json.RawMessage) any {
	if doc == nil {
		return nil
	}
	return doc
}

func notFound(id uuid.UUID) error {
	return fmt.Errorf("%w: %s", job.ErrNotFound, id)
}

// invalidJSON turns Postgres's refusal of a JSON document (jsonb cannot hold
// the character \u0000) into the client's error it is.
func invalidJSON(err error) error {
	if pgErr, ok := errors.AsType[*pgconn.PgError](err); ok && pgErr.Code == "22P05" {
		return &job.ValidationError{Field: "body", Reason: "JSON strings must not contain \\u0000"}
	}
	return err
}
