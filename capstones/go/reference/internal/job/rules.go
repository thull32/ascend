package job

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"regexp"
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
	return e.Field + ": " + e.Reason
}

func invalid(field, format string, args ...any) error {
	return &ValidationError{Field: field, Reason: fmt.Sprintf(format, args...)}
}

// Limits of the API.
const (
	DefaultMaxAttempts = 5
	maxAttemptsLimit   = 20
	priorityLimit      = 100 // priorities run from -priorityLimit to priorityLimit
	ClaimLimit         = 100 // the most jobs one claim may ask for
	maxLeaseSeconds    = 3600
	maxNameLen         = 128 // for worker names and idempotency keys
)

// MaxBackoff caps Backoff, in units of its base.
const MaxBackoff = 300

// Backoff returns how long a job waits after its attempt-th attempt fails:
// base doubled for each attempt after the first, capped at MaxBackoff×base.
func Backoff(attempt int, base time.Duration) time.Duration {
	// 2^9 > MaxBackoff, so the cap applies from the ninth doubling on, and
	// stopping the shift there keeps it far from overflowing.
	doublings := min(max(attempt, 1)-1, 9)
	return min(base<<doublings, MaxBackoff*base)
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
	if err := ValidateQueue(s.Queue); err != nil {
		return err
	}
	if s.Payload == nil {
		return invalid("payload", "is required")
	}
	// The API decodes the payload as a json.RawMessage, which is valid JSON
	// (possibly with leading space), so its first byte names its type.
	if p := bytes.TrimLeft(s.Payload, " \t\r\n"); len(p) == 0 || p[0] != '{' {
		return invalid("payload", "must be a JSON object")
	}
	if s.MaxAttempts < 1 || s.MaxAttempts > maxAttemptsLimit {
		return invalid("max_attempts", "must be from 1 to %d, not %d", maxAttemptsLimit, s.MaxAttempts)
	}
	if s.Priority < -priorityLimit || s.Priority > priorityLimit {
		return invalid("priority", "must be from %d to %d, not %d", -priorityLimit, priorityLimit, s.Priority)
	}
	return validateIdempotencyKey(s.IdempotencyKey)
}

var queueName = regexp.MustCompile(`^[a-z0-9][a-z0-9_-]{0,62}$`)

// ValidateQueue checks a queue name.
func ValidateQueue(name string) error {
	if !queueName.MatchString(name) {
		return invalid("queue", "%q is not a queue name: use 1 to 63 of a-z, 0-9, _ and -, starting with a letter or digit", name)
	}
	return nil
}

// ValidateWorker checks a worker's name.
func ValidateWorker(name string) error {
	if name == "" || len(name) > maxNameLen {
		return invalid("worker", "must be 1 to %d bytes long", maxNameLen)
	}
	return nil
}

// validateIdempotencyKey checks the value of an Idempotency-Key header. An
// empty key means none.
func validateIdempotencyKey(key string) error {
	if len(key) > maxNameLen {
		return invalid("Idempotency-Key", "must be at most %d characters long", maxNameLen)
	}
	for _, c := range []byte(key) {
		if c < '!' || c > '~' {
			return invalid("Idempotency-Key", "must be visible ASCII characters only")
		}
	}
	return nil
}

// ValidateLimit checks how many jobs a claim asks for.
func ValidateLimit(n int) error {
	if n < 1 || n > ClaimLimit {
		return invalid("limit", "must be from 1 to %d, not %d", ClaimLimit, n)
	}
	return nil
}

// ValidateLease checks a lease's length in seconds.
func ValidateLease(seconds int) error {
	if seconds < 1 || seconds > maxLeaseSeconds {
		return invalid("lease_seconds", "must be from 1 to %d, not %d", maxLeaseSeconds, seconds)
	}
	return nil
}

// ValidateFailure checks the error a worker reports.
func ValidateFailure(msg string) error {
	if msg == "" {
		return invalid("error", "is required")
	}
	return nil
}
