// Package storetest checks that a store keeps the contract that api.Store
// documents. Each store's tests call Run, so the in-memory store and the
// Postgres store are held to the same behaviour.
package storetest

import (
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"sync"
	"testing"
	"time"
	"uuid"

	"github.com/google/go-cmp/cmp"

	"example.com/jobq/internal/api"
	"example.com/jobq/internal/job"
)

// Run tests s, which must back failed jobs off from the given base. Every
// test uses queues of its own, so s may hold other data and Run may run
// alongside other tests.
func Run(t *testing.T, s api.Store, backoff time.Duration) {
	tests := []struct {
		name string
		test func(*testing.T, api.Store, time.Duration)
	}{
		{"EnqueueAndGet", testEnqueueAndGet},
		{"Idempotency", testIdempotency},
		{"ConcurrentIdempotency", testConcurrentIdempotency},
		{"Cancel", testCancel},
		{"ClaimOrder", testClaimOrder},
		{"LeaseExpiry", testLeaseExpiry},
		{"Lifecycle", testLifecycle},
		{"ConcurrentClaims", testConcurrentClaims},
		{"Stats", testStats},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			tt.test(t, s, backoff)
		})
	}
}

func testEnqueueAndGet(t *testing.T, s api.Store, _ time.Duration) {
	ctx := t.Context()
	spec := job.Spec{
		Queue:       newQueue(),
		Payload:     json.RawMessage(`{"to":"ada@example.com"}`),
		RunAt:       time.Date(2026, 3, 1, 12, 0, 0, 123456000, time.UTC),
		MaxAttempts: 3,
		Priority:    7,
	}
	j, created, err := s.Enqueue(ctx, spec)
	if err != nil || !created {
		t.Fatalf("Enqueue() = _, %v, %v; want a new job", created, err)
	}
	want := job.New(j.ID, spec, j.CreatedAt)
	if diff := cmp.Diff(want, j, jsonEqual); diff != "" {
		t.Errorf("Enqueue() mismatch (-want +got):\n%s", diff)
	}
	if !j.CreatedAt.Equal(j.CreatedAt.Truncate(time.Microsecond)) {
		t.Errorf("CreatedAt = %v, want whole microseconds", j.CreatedAt)
	}
	got, err := s.Get(ctx, j.ID)
	if err != nil {
		t.Fatalf("Get(%v) error: %v", j.ID, err)
	}
	if diff := cmp.Diff(j, got, jsonEqual); diff != "" {
		t.Errorf("Get() differs from what Enqueue returned (-enqueued +got):\n%s", diff)
	}
	if _, err := s.Get(ctx, uuid.New()); !errors.Is(err, job.ErrNotFound) {
		t.Errorf("Get(unknown id) error = %v, want %v", err, job.ErrNotFound)
	}
}

func testIdempotency(t *testing.T, s api.Store, _ time.Duration) {
	ctx := t.Context()
	spec := newSpec(newQueue())
	spec.IdempotencyKey, spec.Fingerprint = "order-17", []byte("body hash 1")
	first, created, err := s.Enqueue(ctx, spec)
	if err != nil || !created {
		t.Fatalf("first Enqueue() = _, %v, %v; want a new job", created, err)
	}

	again, created, err := s.Enqueue(ctx, spec)
	if err != nil || created || again.ID != first.ID {
		t.Errorf("repeat Enqueue() = job %v, created %v, %v; want job %v, not created", again.ID, created, err, first.ID)
	}

	conflicting := spec
	conflicting.Fingerprint = []byte("body hash 2")
	if _, _, err := s.Enqueue(ctx, conflicting); !errors.Is(err, job.ErrIdempotencyConflict) {
		t.Errorf("Enqueue() with the key and another fingerprint: error = %v, want %v", err, job.ErrIdempotencyConflict)
	}

	elsewhere := spec
	elsewhere.Queue = newQueue()
	other, created, err := s.Enqueue(ctx, elsewhere)
	if err != nil || !created || other.ID == first.ID {
		t.Errorf("Enqueue() with the key on another queue = job %v, created %v, %v; want a new job", other.ID, created, err)
	}
}

func testConcurrentIdempotency(t *testing.T, s api.Store, _ time.Duration) {
	ctx := t.Context()
	spec := newSpec(newQueue())
	spec.IdempotencyKey, spec.Fingerprint = "k", []byte("same body")
	const n = 16
	type outcome struct {
		id      uuid.UUID
		created bool
		err     error
	}
	outcomes := make([]outcome, n)
	var wg sync.WaitGroup
	for i := range n {
		wg.Go(func() {
			j, created, err := s.Enqueue(ctx, spec)
			outcomes[i] = outcome{j.ID, created, err}
		})
	}
	wg.Wait()
	var creations int
	for _, o := range outcomes {
		if o.err != nil {
			t.Fatalf("Enqueue() error: %v", o.err)
		}
		if o.created {
			creations++
		}
		if o.id != outcomes[0].id {
			t.Errorf("concurrent Enqueue() with one key returned jobs %v and %v", o.id, outcomes[0].id)
		}
	}
	if creations != 1 {
		t.Errorf("%d of %d concurrent Enqueue() calls with one key created a job, want 1", creations, n)
	}
}

func testCancel(t *testing.T, s api.Store, _ time.Duration) {
	ctx := t.Context()
	queue := newQueue()
	j := enqueue(t, s, newSpec(queue))
	got, err := s.Cancel(ctx, j.ID)
	if err != nil {
		t.Fatalf("Cancel() error: %v", err)
	}
	if got.State != job.Cancelled {
		t.Errorf("Cancel() state = %s, want %s", got.State, job.Cancelled)
	}
	if _, err := s.Cancel(ctx, j.ID); !errors.Is(err, job.ErrNotCancellable) {
		t.Errorf("second Cancel() error = %v, want %v", err, job.ErrNotCancellable)
	}
	if _, err := s.Cancel(ctx, uuid.New()); !errors.Is(err, job.ErrNotFound) {
		t.Errorf("Cancel(unknown id) error = %v, want %v", err, job.ErrNotFound)
	}
	claimed, _ := claim(t, s, queue, "w", 10, time.Minute)
	if len(claimed) != 0 {
		t.Errorf("Claim() returned %d jobs from a queue with only a cancelled one", len(claimed))
	}
}

func testClaimOrder(t *testing.T, s api.Store, _ time.Duration) {
	queue := newQueue()
	past := time.Now().Add(-time.Hour).UTC().Truncate(time.Second)
	at := func(priority int, runAt time.Time) job.Spec {
		spec := newSpec(queue)
		spec.Priority, spec.RunAt = priority, runAt
		return spec
	}
	// Enqueued out of order; want lists them in claim order.
	low := enqueue(t, s, at(-5, past))
	late := enqueue(t, s, at(0, past.Add(time.Minute)))
	first := enqueue(t, s, at(0, past))
	second := enqueue(t, s, at(0, past)) // same priority and run_at: created later
	high := enqueue(t, s, at(10, past.Add(2*time.Minute)))
	enqueue(t, s, at(100, time.Now().Add(time.Hour))) // not due

	claimed, _ := claim(t, s, queue, "w", 4, time.Minute)
	if diff := cmp.Diff(ids(high, first, second, late), ids(claimed...)); diff != "" {
		t.Errorf("Claim(limit 4) order (-want +got):\n%s", diff)
	}
	claimed, _ = claim(t, s, queue, "w", 4, time.Minute)
	if diff := cmp.Diff(ids(low), ids(claimed...)); diff != "" {
		t.Errorf("second Claim() (-want +got):\n%s", diff)
	}
}

func testLeaseExpiry(t *testing.T, s api.Store, _ time.Duration) {
	ctx := t.Context()
	queue := newQueue()
	spec := newSpec(queue)
	spec.MaxAttempts = 2
	j := enqueue(t, s, spec)
	const lease = 100 * time.Millisecond

	claim(t, s, queue, "w1", 1, lease)
	time.Sleep(lease)
	if _, err := s.Heartbeat(ctx, j.ID, "w1", lease); !errors.Is(err, job.ErrLeaseLost) {
		t.Errorf("Heartbeat() after the lease expired: error = %v, want %v", err, job.ErrLeaseLost)
	}
	if _, err := s.Complete(ctx, j.ID, "w1", nil); !errors.Is(err, job.ErrLeaseLost) {
		t.Errorf("Complete() after the lease expired: error = %v, want %v", err, job.ErrLeaseLost)
	}

	claimed, _ := claim(t, s, queue, "w2", 1, lease)
	if len(claimed) != 1 {
		t.Fatalf("Claim() after a lease expired returned %d jobs, want the expired one", len(claimed))
	}
	if got := claimed[0]; got.ID != j.ID || got.Attempt != 2 || got.Worker != "w2" || got.LastError != job.LeaseExpiredError {
		t.Errorf("reclaimed job = %+v, want id %v, attempt 2, worker w2, last error %q", got, j.ID, job.LeaseExpiredError)
	}

	time.Sleep(lease)
	claimed, expired := claim(t, s, queue, "w3", 1, lease)
	if len(claimed) != 0 || len(expired) != 1 || expired[0].ID != j.ID {
		t.Fatalf("Claim() after the last attempt's lease expired = %v claimed, %v expired; want none claimed, job %v expired",
			ids(claimed...), ids(expired...), j.ID)
	}
	if got := expired[0]; got.State != job.Dead || got.LastError != job.LeaseExpiredError || got.Worker != "" {
		t.Errorf("expired job = %+v, want dead with last error %q and no worker", got, job.LeaseExpiredError)
	}
}

// testLifecycle takes a job through heartbeat, a failure with retry, and
// completion, checking each step's result against the rules of package job.
func testLifecycle(t *testing.T, s api.Store, backoff time.Duration) {
	ctx := t.Context()
	queue := newQueue()
	j := enqueue(t, s, newSpec(queue))
	claimed, _ := claim(t, s, queue, "w1", 1, time.Minute)
	if len(claimed) != 1 {
		t.Fatalf("Claim() returned %d jobs, want 1", len(claimed))
	}
	want := j // the job as the rules of package job say it should be
	want.Claim("w1", time.Minute, claimed[0].UpdatedAt)
	check(t, "Claim()", want, claimed[0], nil)

	if _, err := s.Heartbeat(ctx, j.ID, "w2", time.Minute); !errors.Is(err, job.ErrLeaseLost) {
		t.Errorf("Heartbeat() by another worker: error = %v, want %v", err, job.ErrLeaseLost)
	}
	got, err := s.Heartbeat(ctx, j.ID, "w1", 2*time.Minute)
	apply(t, want.Heartbeat("w1", 2*time.Minute, got.UpdatedAt))
	check(t, "Heartbeat()", want, got, err)

	got, err = s.Fail(ctx, j.ID, "w1", "smtp timeout", true)
	apply(t, want.Fail("w1", "smtp timeout", true, backoff, got.UpdatedAt))
	check(t, "Fail()", want, got, err)

	if _, err := s.Complete(ctx, j.ID, "w1", nil); !errors.Is(err, job.ErrLeaseLost) {
		t.Errorf("Complete() of a queued job: error = %v, want %v", err, job.ErrLeaseLost)
	}

	time.Sleep(time.Until(got.RunAt))
	claimed, _ = claim(t, s, queue, "w2", 1, time.Minute)
	if len(claimed) != 1 {
		t.Fatalf("Claim() after the backoff returned %d jobs, want 1", len(claimed))
	}
	got, err = s.Complete(ctx, j.ID, "w2", json.RawMessage(`{"sent":true}`))
	want.Claim("w2", time.Minute, claimed[0].UpdatedAt)
	apply(t, want.Complete("w2", json.RawMessage(`{"sent":true}`), got.UpdatedAt))
	check(t, "Complete()", want, got, err)

	stored, err := s.Get(ctx, j.ID)
	check(t, "Get() after Complete()", want, stored, err)

	if _, err := s.Fail(ctx, uuid.New(), "w2", "x", true); !errors.Is(err, job.ErrNotFound) {
		t.Errorf("Fail(unknown id) error = %v, want %v", err, job.ErrNotFound)
	}
}

// testConcurrentClaims checks what concurrent claims can be seen to do from
// their results: no job goes to two of them, and none comes back short while
// enough jobs are ready. It cannot tell whether a claim waited for another's
// row locks (Postgres refills a LIMIT after a lock wait, so plain FOR UPDATE
// also returns full batches): the conformance suite's m3 SkipLockedTest
// checks that, by timing claims while another server's claim holds locks.
func testConcurrentClaims(t *testing.T, s api.Store, _ time.Duration) {
	ctx := t.Context()
	queue := newQueue()
	const (
		claimers = 8
		limit    = 5
		rounds   = 4
	)
	for range claimers * limit * rounds {
		enqueue(t, s, newSpec(queue))
	}
	seen := make(map[uuid.UUID]bool)
	for round := range rounds {
		results := make([][]job.Job, claimers)
		errs := make([]error, claimers)
		start := make(chan struct{})
		var wg sync.WaitGroup
		for i := range claimers {
			wg.Go(func() {
				<-start // released together, so that the claims overlap
				results[i], _, errs[i] = s.Claim(ctx, queue, fmt.Sprintf("w%d", i), limit, time.Minute)
			})
		}
		close(start)
		wg.Wait()
		for i, claimed := range results {
			if errs[i] != nil {
				t.Fatalf("round %d: Claim() error: %v", round, errs[i])
			}
			if len(claimed) != limit {
				t.Errorf("round %d: a Claim(limit %d) among %d concurrent ones returned %d jobs, want %d: with enough jobs ready, a claim must not come back short because others hold some",
					round, limit, claimers, len(claimed), limit)
			}
			for _, j := range claimed {
				if seen[j.ID] {
					t.Errorf("round %d: job %v was handed out twice", round, j.ID)
				}
				seen[j.ID] = true
			}
		}
	}
	if len(seen) != claimers*limit*rounds {
		t.Errorf("concurrent claims handed out %d distinct jobs, want %d", len(seen), claimers*limit*rounds)
	}
}

func testStats(t *testing.T, s api.Store, _ time.Duration) {
	ctx := t.Context()
	queue := newQueue()
	for range 4 {
		enqueue(t, s, newSpec(queue))
	}
	cancelled := enqueue(t, s, newSpec(queue))
	if _, err := s.Cancel(ctx, cancelled.ID); err != nil {
		t.Fatalf("Cancel() error: %v", err)
	}
	claimed, _ := claim(t, s, queue, "w", 3, time.Minute)
	if _, err := s.Complete(ctx, claimed[0].ID, "w", nil); err != nil {
		t.Fatalf("Complete() error: %v", err)
	}
	if _, err := s.Fail(ctx, claimed[1].ID, "w", "boom", false); err != nil {
		t.Fatalf("Fail() error: %v", err)
	}
	enqueue(t, s, newSpec(newQueue())) // another queue's job counts there only

	got, err := s.Stats(ctx, queue)
	if err != nil {
		t.Fatalf("Stats() error: %v", err)
	}
	want := job.Stats{Queued: 1, Running: 1, Succeeded: 1, Dead: 1, Cancelled: 1}
	if got != want {
		t.Errorf("Stats() = %+v, want %+v", got, want)
	}
	if got, err := s.Stats(ctx, newQueue()); err != nil || got != (job.Stats{}) {
		t.Errorf("Stats(empty queue) = %+v, %v; want zeros", got, err)
	}
}

// jsonEqual compares JSON documents by value: a store may reformat them.
var jsonEqual = cmp.FilterValues(func(a, b json.RawMessage) bool { return true },
	cmp.Comparer(func(a, b json.RawMessage) bool {
		if a == nil || b == nil {
			return a == nil && b == nil
		}
		var va, vb any
		return json.Unmarshal(a, &va) == nil && json.Unmarshal(b, &vb) == nil && cmp.Equal(va, vb)
	}))

func check(t *testing.T, op string, want, got job.Job, err error) {
	t.Helper()
	if err != nil {
		t.Fatalf("%s error: %v", op, err)
	}
	if diff := cmp.Diff(want, got, jsonEqual); diff != "" {
		t.Errorf("%s mismatch (-want +got):\n%s", op, diff)
	}
}

// apply fails the test if a transition of the expected job was refused.
func apply(t *testing.T, err error) {
	t.Helper()
	if err != nil {
		t.Fatalf("the rules refuse the transition the store made: %v", err)
	}
}

func newQueue() string {
	return "storetest-" + strings.ToLower(rand.Text()[:12])
}

func newSpec(queue string) job.Spec {
	return job.Spec{Queue: queue, Payload: json.RawMessage(`{}`), MaxAttempts: job.DefaultMaxAttempts}
}

func enqueue(t *testing.T, s api.Store, spec job.Spec) job.Job {
	t.Helper()
	j, _, err := s.Enqueue(t.Context(), spec)
	if err != nil {
		t.Fatalf("Enqueue() error: %v", err)
	}
	return j
}

func claim(t *testing.T, s api.Store, queue, worker string, limit int, lease time.Duration) (claimed, expired []job.Job) {
	t.Helper()
	claimed, expired, err := s.Claim(t.Context(), queue, worker, limit, lease)
	if err != nil {
		t.Fatalf("Claim() error: %v", err)
	}
	return claimed, expired
}

func ids(jobs ...job.Job) []uuid.UUID {
	out := make([]uuid.UUID, 0, len(jobs))
	for _, j := range jobs {
		out = append(out, j.ID)
	}
	return out
}
