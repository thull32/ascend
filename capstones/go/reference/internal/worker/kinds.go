package worker

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"time"
)

// A permanentError fails a job for good: retrying cannot help.
type permanentError struct{ err error }

func (e *permanentError) Error() string { return e.err.Error() }
func (e *permanentError) Unwrap() error { return e.err }

func permanent(format string, args ...any) error {
	return &permanentError{fmt.Errorf(format, args...)}
}

// handle runs a job by the kind its payload names, and returns its result.
// The kinds exist so that the conformance suite can observe the worker (see
// SPEC.md). A handler must return promptly once ctx is cancelled: its job
// will run again elsewhere.
func handle(ctx context.Context, j claimedJob) (json.RawMessage, error) {
	var kind struct {
		Kind string `json:"kind"`
	}
	if err := json.Unmarshal(j.Payload, &kind); err != nil {
		return nil, permanent("reading payload.kind: %v", err)
	}
	switch kind.Kind {
	case "echo":
		var p struct {
			Value json.RawMessage `json:"value"`
		}
		if err := decode(j.Payload, &p); err != nil {
			return nil, err
		}
		return p.Value, nil
	case "sleep":
		var p struct {
			MS *int `json:"ms"`
		}
		if err := decode(j.Payload, &p); err != nil {
			return nil, err
		}
		if p.MS == nil || *p.MS < 0 {
			return nil, permanent("sleep: payload.ms must be an integer >= 0")
		}
		return sleep(ctx, time.Duration(*p.MS)*time.Millisecond)
	case "fail":
		var p struct {
			Error *string `json:"error"`
		}
		if err := decode(j.Payload, &p); err != nil {
			return nil, err
		}
		if p.Error == nil {
			return nil, permanent("fail: payload.error must be a string")
		}
		return nil, errors.New(*p.Error)
	case "flaky":
		var p struct {
			SucceedOn *int `json:"succeed_on"`
		}
		if err := decode(j.Payload, &p); err != nil {
			return nil, err
		}
		if p.SucceedOn == nil || *p.SucceedOn < 1 {
			return nil, permanent("flaky: payload.succeed_on must be an integer >= 1")
		}
		if j.Attempt < *p.SucceedOn {
			return nil, fmt.Errorf("flaky: attempt %d of the %d it takes", j.Attempt, *p.SucceedOn)
		}
		return json.Marshal(map[string]int{"attempt": j.Attempt})
	default:
		return nil, permanent("unknown kind %q", kind.Kind)
	}
}

// decode reads a payload into dst. A payload the kind cannot read will not
// improve with retries, so the failure is permanent.
func decode(payload json.RawMessage, dst any) error {
	if err := json.Unmarshal(payload, dst); err != nil {
		return permanent("reading payload: %v", err)
	}
	return nil
}

func sleep(ctx context.Context, d time.Duration) (json.RawMessage, error) {
	started := time.Now()
	select {
	case <-ctx.Done():
		return nil, ctx.Err()
	case <-time.After(d):
	}
	return json.Marshal(map[string]time.Time{"started_at": started.UTC(), "finished_at": time.Now().UTC()})
}
