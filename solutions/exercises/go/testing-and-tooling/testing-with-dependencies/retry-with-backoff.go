package exercise

import (
	"context"
	"errors"
	"math/rand/v2"
	"time"
)

// ErrPermanent marks an error that retrying cannot fix. Wrap it to stop Retry.
var ErrPermanent = errors.New("permanent failure")

// Policy says how many times to call and how long to wait in between.
type Policy struct {
	Attempts int           // calls in total, at least 1
	Base     time.Duration // backoff before the second call; doubles after each failure
	Max      time.Duration // cap on a single backoff
}

// Retry calls op until it succeeds, returns an error wrapping ErrPermanent,
// or has been called p.Attempts times. Between calls it waits a random time
// up to the backoff (full jitter): up to Base, then 2*Base, 4*Base, ...,
// never more than Max. It returns op's last error, or ctx's error if ctx
// ends first.
func Retry(ctx context.Context, p Policy, op func(context.Context) error) error {
	var err error
	for attempt := range p.Attempts {
		if attempt > 0 {
			backoff := min(p.Base<<(attempt-1), p.Max)
			t := time.NewTimer(rand.N(backoff + 1))
			select {
			case <-ctx.Done():
				t.Stop()
				return errors.Join(ctx.Err(), err)
			case <-t.C:
			}
		}
		if ctxErr := ctx.Err(); ctxErr != nil {
			return errors.Join(ctxErr, err)
		}
		if err = op(ctx); err == nil || errors.Is(err, ErrPermanent) {
			return err
		}
	}
	return err
}
