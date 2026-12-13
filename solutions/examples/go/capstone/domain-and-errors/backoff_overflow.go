package main

import (
	"fmt"
	"time"
)

// maxBackoff caps the backoff, in units of its base.
const maxBackoff = 300

// naiveBackoff is the first version most people write: double the base once
// per attempt after the first, then cap.
func naiveBackoff(attempt int, base time.Duration) time.Duration {
	return min(base<<(attempt-1), maxBackoff*base)
}

// backoff stops doubling once the cap is certain to apply (2^9 > 300), so
// the shift never comes near the top bit of an int64.
func backoff(attempt int, base time.Duration) time.Duration {
	doublings := min(max(attempt, 1)-1, 9)
	return min(base<<doublings, maxBackoff*base)
}

func main() {
	for _, n := range []int{1, 9, 10, 34, 35, 36, 63, 64, 1000} {
		fmt.Printf("attempt %4d: naive %-20v capped %v\n", n, naiveBackoff(n, time.Second), backoff(n, time.Second))
	}
}
