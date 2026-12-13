package job

import (
	"encoding/json"
	"errors"
	"time"
)

// Errors of the job lifecycle. Stores return them, possibly wrapped, and the
// API maps each to its own status and code: test with [errors.Is].
var (
	ErrNotFound            = errors.New("job not found")
	ErrNotCancellable      = errors.New("only a queued job can be cancelled")
	ErrLeaseLost           = errors.New("the worker does not hold a live lease on the job")
	ErrIdempotencyConflict = errors.New("the idempotency key was used with a different request")
)

// A ValidationError reports a request that breaks one of the API's rules.
type ValidationError struct {
	Field  string // the member or header at fault, as the client spelled it
	Reason string
}

func (e *ValidationError) Error() string {
	panic("TODO(milestone 1): name the field, then the reason")
}

// Limits of the API that other packages need. SPEC.md has the rest.
const (
	DefaultMaxAttempts = 5
	ClaimLimit         = 100 // the most jobs one claim may ask for
)

// MaxBackoff caps Backoff, in units of its base.
const MaxBackoff = 300

// Backoff returns how long a job waits after its attempt-th attempt fails:
// base doubled for each attempt after the first, capped at MaxBackoff×base.
func Backoff(attempt int, base time.Duration) time.Duration {
	panic("TODO(milestone 1): mind the overflow of a large attempt")
}

// A Spec describes a job to enqueue: everything the client chooses about it.
type Spec struct {
	Queue       string
	Payload     json.RawMessage
	RunAt       time.Time // zero means now
	MaxAttempts int
	Priority    int

	// IdempotencyKey, if set, makes the enqueue safe to retry: a second Spec
	// with the same key on the same queue creates nothing. Fingerprint
	// identifies the request that carried the key, so that a different
	// request reusing it is caught (the API uses a hash of the body).
	IdempotencyKey string
	Fingerprint    []byte
}

// Validate reports the first rule s breaks, as a *ValidationError.
func (s Spec) Validate() error {
	panic("TODO(milestone 1): queue, payload (a JSON object), max_attempts, priority, Idempotency-Key")
}

// ValidateQueue checks a queue name.
func ValidateQueue(name string) error {
	panic("TODO(milestone 1)")
}

// ValidateWorker checks a worker's name.
func ValidateWorker(name string) error {
	panic("TODO(milestone 1)")
}

// ValidateLimit checks how many jobs a claim asks for.
func ValidateLimit(n int) error {
	panic("TODO(milestone 1)")
}

// ValidateLease checks a lease's length in seconds.
func ValidateLease(seconds int) error {
	panic("TODO(milestone 1)")
}

// ValidateFailure checks the error a worker reports.
func ValidateFailure(msg string) error {
	panic("TODO(milestone 1)")
}
