package job_test

import (
	"encoding/json"
	"errors"
	"math/rand/v2"
	"slices"
	"testing"
	"time"
	"uuid"

	"github.com/google/go-cmp/cmp"

	"example.com/jobq/internal/job"
)

var (
	t0    = time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	jobID = uuid.MustParse("0190f5c2-0000-7000-8000-000000000001")
)

func queued() job.Job {
	return job.New(jobID, job.Spec{
		Queue:       "emails",
		Payload:     json.RawMessage(`{"to":"ada@example.com"}`),
		MaxAttempts: 3,
		Priority:    1,
	}, t0)
}

// running returns a job that worker "w1" claimed at t0 for a minute, on the
// given attempt.
func running(attempt int) job.Job {
	j := queued()
	j.Attempt = attempt - 1
	j.Claim("w1", time.Minute, t0)
	return j
}

func TestNew(t *testing.T) {
	spec := job.Spec{Queue: "emails", Payload: json.RawMessage(`{}`), MaxAttempts: 5, Priority: -3}
	later := t0.Add(time.Hour)
	tests := []struct {
		name      string
		runAt     time.Time
		wantRunAt time.Time
	}{
		{name: "run_at defaults to now", wantRunAt: t0},
		{name: "run_at as given", runAt: later, wantRunAt: later},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			spec.RunAt = tt.runAt
			got := job.New(jobID, spec, t0)
			want := job.Job{
				ID:          jobID,
				Queue:       "emails",
				State:       job.Queued,
				Payload:     json.RawMessage(`{}`),
				MaxAttempts: 5,
				Priority:    -3,
				RunAt:       tt.wantRunAt,
				CreatedAt:   t0,
				UpdatedAt:   t0,
			}
			if diff := cmp.Diff(want, got); diff != "" {
				t.Errorf("New() mismatch (-want +got):\n%s", diff)
			}
		})
	}
}

func TestReady(t *testing.T) {
	expired := t0.Add(time.Minute) // running(n) holds its lease until then
	tests := []struct {
		name string
		job  job.Job
		now  time.Time
		want bool
	}{
		{name: "queued and due", job: queued(), now: t0, want: true},
		{name: "queued, not yet due", job: queued(), now: t0.Add(-time.Nanosecond), want: false},
		{name: "running on a live lease", job: running(1), now: expired.Add(-time.Nanosecond), want: false},
		{name: "running on an expired lease", job: running(1), now: expired, want: true},
		{name: "expired on the last attempt", job: running(3), now: expired, want: false},
		{name: "succeeded", job: job.Job{State: job.Succeeded}, now: t0, want: false},
		{name: "cancelled", job: job.Job{State: job.Cancelled}, now: t0, want: false},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if got := tt.job.Ready(tt.now); got != tt.want {
				t.Errorf("Ready(%v) = %v, want %v", tt.now, got, tt.want)
			}
		})
	}
}

// TestTransitions applies one operation to a job and compares the whole job
// afterwards, so that a transition that changes a field it should not is
// caught as surely as one that forgets a field it should change.
func TestTransitions(t *testing.T) {
	now := t0.Add(10 * time.Second)
	const base = time.Second
	tests := []struct {
		name    string
		job     job.Job
		op      func(*job.Job) error
		want    func(*job.Job) // edits the starting job into the expected one
		wantErr error
	}{
		{
			name: "claim a queued job",
			job:  queued(),
			op:   func(j *job.Job) error { j.Claim("w2", 30*time.Second, now); return nil },
			want: func(j *job.Job) {
				j.State, j.Attempt, j.Worker = job.Running, 1, "w2"
				j.LeaseExpiresAt, j.UpdatedAt = now.Add(30*time.Second), now
			},
		},
		{
			name: "claim back from an expired lease records the lost attempt",
			job:  running(1),
			op:   func(j *job.Job) error { j.Claim("w2", time.Minute, now.Add(time.Hour)); return nil },
			want: func(j *job.Job) {
				j.Attempt, j.Worker, j.LastError = 2, "w2", job.LeaseExpiredError
				j.LeaseExpiresAt, j.UpdatedAt = now.Add(time.Hour+time.Minute), now.Add(time.Hour)
			},
		},
		{
			name: "expire on the last attempt",
			job:  running(3),
			op:   func(j *job.Job) error { j.Expire(now); return nil },
			want: func(j *job.Job) {
				j.State, j.LastError, j.Worker, j.LeaseExpiresAt, j.UpdatedAt = job.Dead, job.LeaseExpiredError, "", time.Time{}, now
			},
		},
		{
			name: "heartbeat extends the lease from now",
			job:  running(1),
			op:   func(j *job.Job) error { return j.Heartbeat("w1", 5*time.Second, now) },
			want: func(j *job.Job) { j.LeaseExpiresAt, j.UpdatedAt = now.Add(5*time.Second), now },
		},
		{
			name:    "heartbeat from another worker",
			job:     running(1),
			op:      func(j *job.Job) error { return j.Heartbeat("w2", time.Minute, now) },
			wantErr: job.ErrLeaseLost,
		},
		{
			name:    "heartbeat on an expired lease",
			job:     running(1),
			op:      func(j *job.Job) error { return j.Heartbeat("w1", time.Minute, t0.Add(time.Minute)) },
			wantErr: job.ErrLeaseLost,
		},
		{
			name:    "heartbeat on a queued job",
			job:     queued(),
			op:      func(j *job.Job) error { return j.Heartbeat("w1", time.Minute, now) },
			wantErr: job.ErrLeaseLost,
		},
		{
			name: "complete",
			job:  running(1),
			op:   func(j *job.Job) error { return j.Complete("w1", json.RawMessage(`{"sent":true}`), now) },
			want: func(j *job.Job) {
				j.State, j.Result, j.Worker, j.LeaseExpiresAt, j.UpdatedAt = job.Succeeded, json.RawMessage(`{"sent":true}`), "", time.Time{}, now
			},
		},
		{
			name:    "complete from another worker",
			job:     running(1),
			op:      func(j *job.Job) error { return j.Complete("w2", nil, now) },
			wantErr: job.ErrLeaseLost,
		},
		{
			name:    "complete twice",
			job:     job.Job{State: job.Succeeded},
			op:      func(j *job.Job) error { return j.Complete("w1", nil, now) },
			wantErr: job.ErrLeaseLost,
		},
		{
			name: "fail with attempts left backs off",
			job:  running(2),
			op:   func(j *job.Job) error { return j.Fail("w1", "smtp timeout", true, base, now) },
			want: func(j *job.Job) {
				j.State, j.LastError, j.RunAt = job.Queued, "smtp timeout", now.Add(2*base)
				j.Worker, j.LeaseExpiresAt, j.UpdatedAt = "", time.Time{}, now
			},
		},
		{
			name: "fail on the last attempt",
			job:  running(3),
			op:   func(j *job.Job) error { return j.Fail("w1", "smtp timeout", true, base, now) },
			want: func(j *job.Job) {
				j.State, j.LastError, j.Worker, j.LeaseExpiresAt, j.UpdatedAt = job.Dead, "smtp timeout", "", time.Time{}, now
			},
		},
		{
			name: "fail without retry",
			job:  running(1),
			op:   func(j *job.Job) error { return j.Fail("w1", "bad address", false, base, now) },
			want: func(j *job.Job) {
				j.State, j.LastError, j.Worker, j.LeaseExpiresAt, j.UpdatedAt = job.Dead, "bad address", "", time.Time{}, now
			},
		},
		{
			name:    "fail from another worker",
			job:     running(1),
			op:      func(j *job.Job) error { return j.Fail("w2", "x", true, base, now) },
			wantErr: job.ErrLeaseLost,
		},
		{
			name: "cancel a queued job",
			job:  queued(),
			op:   func(j *job.Job) error { return j.Cancel(now) },
			want: func(j *job.Job) { j.State, j.UpdatedAt = job.Cancelled, now },
		},
		{
			name:    "cancel a running job",
			job:     running(1),
			op:      func(j *job.Job) error { return j.Cancel(now) },
			wantErr: job.ErrNotCancellable,
		},
		{
			name:    "cancel a cancelled job",
			job:     job.Job{State: job.Cancelled},
			op:      func(j *job.Job) error { return j.Cancel(now) },
			wantErr: job.ErrNotCancellable,
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got := tt.job
			err := tt.op(&got)
			if !errors.Is(err, tt.wantErr) {
				t.Fatalf("error = %v, want %v", err, tt.wantErr)
			}
			want := tt.job // a refused operation leaves the job as it was
			if tt.want != nil {
				tt.want(&want)
			}
			if diff := cmp.Diff(want, got); diff != "" {
				t.Errorf("job mismatch (-want +got):\n%s", diff)
			}
		})
	}
}

func TestBackoff(t *testing.T) {
	tests := []struct {
		attempt int
		base    time.Duration
		want    time.Duration
	}{
		{attempt: 1, base: time.Second, want: time.Second},
		{attempt: 2, base: time.Second, want: 2 * time.Second},
		{attempt: 3, base: time.Second, want: 4 * time.Second},
		{attempt: 9, base: time.Second, want: 256 * time.Second},
		{attempt: 10, base: time.Second, want: 300 * time.Second},
		{attempt: 20, base: time.Second, want: 300 * time.Second},
		{attempt: 1000, base: time.Second, want: 300 * time.Second},
		{attempt: 1, base: 20 * time.Millisecond, want: 20 * time.Millisecond},
		{attempt: 4, base: 20 * time.Millisecond, want: 160 * time.Millisecond},
		{attempt: 0, base: time.Second, want: time.Second}, // no attempt yet: treated as the first
	}
	for _, tt := range tests {
		if got := job.Backoff(tt.attempt, tt.base); got != tt.want {
			t.Errorf("Backoff(%d, %v) = %v, want %v", tt.attempt, tt.base, got, tt.want)
		}
	}
}

func TestClaimOrder(t *testing.T) {
	at := func(d time.Duration) time.Time { return t0.Add(d) }
	// In claim order.
	want := []job.Job{
		{ID: uuid.MustParse("00000000-0000-0000-0000-000000000009"), Priority: 5, RunAt: at(time.Hour), CreatedAt: at(time.Hour)},
		{ID: uuid.MustParse("00000000-0000-0000-0000-000000000008"), Priority: 0, RunAt: at(0), CreatedAt: at(time.Minute)},
		{ID: uuid.MustParse("00000000-0000-0000-0000-000000000007"), Priority: 0, RunAt: at(time.Second), CreatedAt: at(0)},
		{ID: uuid.MustParse("00000000-0000-0000-0000-000000000006"), Priority: 0, RunAt: at(time.Second), CreatedAt: at(time.Second)},
		{ID: uuid.MustParse("00000000-0000-0000-0000-000000000001"), Priority: -1, RunAt: at(time.Second), CreatedAt: at(time.Second)},
		{ID: uuid.MustParse("00000000-0000-0000-0000-000000000002"), Priority: -1, RunAt: at(time.Second), CreatedAt: at(time.Second)},
	}
	r := rand.New(rand.NewPCG(1, 2))
	for range 10 {
		got := slices.Clone(want)
		r.Shuffle(len(got), func(i, j int) { got[i], got[j] = got[j], got[i] })
		slices.SortFunc(got, job.ClaimOrder)
		if diff := cmp.Diff(want, got); diff != "" {
			t.Fatalf("sorted with ClaimOrder (-want +got):\n%s", diff)
		}
	}
}

func TestStatsAdd(t *testing.T) {
	var got job.Stats
	got.Add(job.Queued, 3)
	got.Add(job.Running, 2)
	got.Add(job.Succeeded, 1)
	got.Add(job.Dead, 4)
	got.Add(job.Cancelled, 5)
	got.Add(job.Queued, 1)
	want := job.Stats{Queued: 4, Running: 2, Succeeded: 1, Dead: 4, Cancelled: 5}
	if got != want {
		t.Errorf("Stats = %+v, want %+v", got, want)
	}
}

func TestStateTerminal(t *testing.T) {
	for s, want := range map[job.State]bool{
		job.Queued: false, job.Running: false, job.Succeeded: true, job.Dead: true, job.Cancelled: true,
	} {
		if got := s.Terminal(); got != want {
			t.Errorf("%s.Terminal() = %v, want %v", s, got, want)
		}
	}
}
