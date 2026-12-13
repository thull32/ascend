package main

import (
	"fmt"
	"time"
)

// Backoff computes exponentially growing delays between retries.
// Create one with NewBackoff.
type Backoff struct {
	base, max time.Duration // invariant: 0 < base <= max
}

// NewBackoff returns a Backoff whose delays start at base and stop growing at max.
func NewBackoff(base, max time.Duration) (*Backoff, error) {
	if base <= 0 || max < base {
		return nil, fmt.Errorf("backoff: need 0 < base <= max, got base=%v max=%v", base, max)
	}
	return &Backoff{base: base, max: max}, nil
}

// Next returns the delay before retry number attempt (0, 1, 2, ...).
func (b *Backoff) Next(attempt int) time.Duration {
	d := b.base << attempt
	if d > b.max || d <= 0 {
		return b.max
	}
	return d
}

func main() {
	b, err := NewBackoff(100*time.Millisecond, 2*time.Second)
	fmt.Println(b.Next(0), b.Next(3), b.Next(10), err)

	_, err = NewBackoff(time.Second, 0)
	fmt.Println(err)

	var zero Backoff // nothing stops a caller from skipping NewBackoff
	fmt.Println(zero.Next(0), zero.Next(3))
}
