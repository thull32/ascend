package exercise

import (
	"context"
	"fmt"
	"time"
)

// Retry calls an operation until it succeeds, at most Attempts times. Each
// attempt may take at most PerAttempt. After a failed attempt it waits
// Backoff, doubling the wait after every failure.
type Retry struct {
	Attempts   int
	Backoff    time.Duration
	PerAttempt time.Duration
}

// Do runs op under the retry policy and returns nil once an attempt
// succeeds, or the last attempt's error, wrapped. It stops as soon as ctx is
// done, and then returns ctx's error, wrapped.
func (r Retry) Do(ctx context.Context, op func(context.Context) error) error {
	backoff := r.Backoff
	var err error
	for attempt := 1; attempt <= r.Attempts; attempt++ {
		if cerr := ctx.Err(); cerr != nil {
			return fmt.Errorf("stopped before attempt %d: %w", attempt, cerr)
		}
		actx, cancel := context.WithTimeout(ctx, r.PerAttempt)
		err = op(actx)
		cancel()
		if err == nil {
			return nil
		}
		if attempt == r.Attempts {
			break
		}
		t := time.NewTimer(backoff)
		select {
		case <-t.C:
		case <-ctx.Done():
			t.Stop()
			return fmt.Errorf("stopped after attempt %d: %w", attempt, ctx.Err())
		}
		backoff *= 2
	}
	return fmt.Errorf("gave up after %d attempts: %w", r.Attempts, err)
}
