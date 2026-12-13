// Package job defines a job, the rules by which it moves between states, and
// the errors those rules produce.
//
// The package does no I/O. The stores persist jobs and the HTTP API exposes
// them, and both defer to the rules here, so the rules are written and tested
// once. The texts of the errors in this package are written for API clients:
// the API sends them as they are.
package job

import (
	"encoding/json"
	"time"
	"uuid"
)

// State is where a job is in its life. See SPEC.md for the diagram.
type State string

// The states a job can be in.
const (
	Queued    State = "queued"
	Running   State = "running"
	Succeeded State = "succeeded"
	Dead      State = "dead"
	Cancelled State = "cancelled"
)

// Terminal reports whether nothing can move a job out of s.
func (s State) Terminal() bool {
	panic("TODO(milestone 1): succeeded, dead and cancelled are terminal")
}

// LeaseExpiredError is the last error of an attempt whose worker stopped
// heartbeating before it reported.
const LeaseExpiredError = "lease expired"

// A Job is a payload on a queue and everything the queue knows about it.
//
// Fields that apply only in some states hold their zero value in the others:
// a job that is not running has no Worker and a zero LeaseExpiresAt.
type Job struct {
	ID          uuid.UUID
	Queue       string
	State       State
	Payload     json.RawMessage // a JSON object
	Result      json.RawMessage // nil unless Succeeded, and nil then if the worker reported none
	LastError   string          // empty until an attempt fails
	Attempt     int             // attempts so far: 0 until the first claim
	MaxAttempts int
	Priority    int

	RunAt          time.Time // not claimed before this
	LeaseExpiresAt time.Time // zero unless Running
	Worker         string    // empty unless Running

	CreatedAt time.Time
	UpdatedAt time.Time
}

// New returns a queued job made from spec, which the caller has validated.
// A zero spec.RunAt means now.
func New(id uuid.UUID, spec Spec, now time.Time) Job {
	panic("TODO(milestone 1): a queued job, created and updated now")
}

// LeaseExpired reports whether j is running on a lease that has run out
// (now is at or after LeaseExpiresAt).
func (j *Job) LeaseExpired(now time.Time) bool {
	panic("TODO(milestone 1)")
}

// AttemptsLeft reports whether j may be attempted again.
func (j *Job) AttemptsLeft() bool {
	panic("TODO(milestone 1)")
}

// Ready reports whether a claim may hand j to a worker: it is queued and due,
// or its worker's lease has expired and it has attempts left.
func (j *Job) Ready(now time.Time) bool {
	panic("TODO(milestone 1)")
}

// Claim hands j to worker until now+lease. The caller has checked that j is
// Ready. Taking a job back from an expired lease records the lost attempt
// (LastError becomes LeaseExpiredError).
func (j *Job) Claim(worker string, lease time.Duration, now time.Time) {
	panic("TODO(milestone 1)")
}

// Expire buries a job whose lease expired on its last attempt. The caller has
// checked that j.LeaseExpired and that it has no attempts left.
func (j *Job) Expire(now time.Time) {
	panic("TODO(milestone 1)")
}

// Heartbeat extends worker's lease on j to now+lease. It returns ErrLeaseLost
// unless worker holds a live lease on j.
func (j *Job) Heartbeat(worker string, lease time.Duration, now time.Time) error {
	panic("TODO(milestone 1)")
}

// Complete records that j succeeded with result, which may be nil. It returns
// ErrLeaseLost unless worker holds a live lease on j.
func (j *Job) Complete(worker string, result json.RawMessage, now time.Time) error {
	panic("TODO(milestone 1)")
}

// Fail records that worker's attempt at j failed with msg. If retry is set and
// j has attempts left, j is queued again after a backoff with the given base;
// otherwise it is dead. Fail returns ErrLeaseLost unless worker holds a live
// lease on j.
func (j *Job) Fail(worker, msg string, retry bool, base time.Duration, now time.Time) error {
	panic("TODO(milestone 1)")
}

// Cancel cancels a queued job. It returns ErrNotCancellable for a job in any
// other state.
func (j *Job) Cancel(now time.Time) error {
	panic("TODO(milestone 1)")
}

// ClaimOrder compares two jobs by the order in which a claim hands them out:
// higher priority first, then earlier run_at, then earlier creation, then id
// so that the order is total. It is a comparison function for
// [slices.SortFunc].
func ClaimOrder(a, b Job) int {
	panic("TODO(milestone 1)")
}

// Stats counts a queue's jobs by state.
type Stats struct {
	Queued, Running, Succeeded, Dead, Cancelled int
}

// Add counts n more jobs in state s.
func (st *Stats) Add(s State, n int) {
	panic("TODO(milestone 1)")
}
