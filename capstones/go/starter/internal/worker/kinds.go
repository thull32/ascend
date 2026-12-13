package worker

import (
	"context"
	"encoding/json"
)

// A permanentError fails a job for good: retrying cannot help.
type permanentError struct{ err error }

func (e *permanentError) Error() string { return e.err.Error() }
func (e *permanentError) Unwrap() error { return e.err }

// handle runs a job by the kind its payload names (SPEC.md, "Job kinds"), and
// returns its result. A handler must return promptly once ctx is cancelled:
// its job will run again elsewhere.
func handle(ctx context.Context, j claimedJob) (json.RawMessage, error) {
	panic("TODO(milestone 4): echo, sleep, fail, flaky; anything else fails permanently")
}
