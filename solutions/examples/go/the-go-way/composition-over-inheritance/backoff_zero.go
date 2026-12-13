package main

import (
	"fmt"
	"time"
)

const (
	DefaultBase = 100 * time.Millisecond
	DefaultMax  = 30 * time.Second
)

// Backoff computes exponentially growing delays between retries.
// The zero value is ready to use: delays start at DefaultBase and stop
// growing at DefaultMax. Set Base or Max to change them.
type Backoff struct {
	Base time.Duration // zero means DefaultBase
	Max  time.Duration // zero means DefaultMax
}

// Next returns the delay before retry number attempt (0, 1, 2, ...).
func (b Backoff) Next(attempt int) time.Duration {
	base, maxDelay := b.Base, b.Max
	if base <= 0 {
		base = DefaultBase
	}
	if maxDelay <= 0 {
		maxDelay = DefaultMax
	}
	d := base << attempt
	if d > maxDelay || d <= 0 {
		return maxDelay
	}
	return d
}

func main() {
	var zero Backoff
	fmt.Println(zero.Next(0), zero.Next(3), zero.Next(10))
	fast := Backoff{Base: 10 * time.Millisecond, Max: time.Second}
	fmt.Println(fast.Next(0), fast.Next(3), fast.Next(10))
}
