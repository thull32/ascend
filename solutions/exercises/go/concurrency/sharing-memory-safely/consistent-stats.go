package exercise

import (
	"sync"
	"time"
)

// A Snapshot is the count of requests and the time of the latest one, as
// they were at one moment. LastAt is zero when Requests is 0.
type Snapshot struct {
	Requests int64
	LastAt   time.Time
}

// Stats counts requests and remembers when the latest one happened. It is
// safe for concurrent use.
type Stats struct {
	clock func() time.Time

	// mu guards requests and lastAt, which change together: a reader must
	// never see one updated without the other.
	mu       sync.Mutex
	requests int64
	lastAt   time.Time
}

// NewStats returns empty Stats that read the time from clock.
func NewStats(clock func() time.Time) *Stats {
	return &Stats{clock: clock}
}

// Record counts one request, at the time the clock gives.
func (s *Stats) Record() {
	// The clock is the caller's code: call it before taking the lock.
	now := s.clock()
	s.mu.Lock()
	defer s.mu.Unlock()
	s.requests++
	// Requests can reach the lock in a different order from their clock
	// readings, so keep the latest time rather than the last one to arrive.
	if now.After(s.lastAt) {
		s.lastAt = now
	}
}

// Snapshot returns the count and the time of the latest request together.
func (s *Stats) Snapshot() Snapshot {
	s.mu.Lock()
	defer s.mu.Unlock()
	return Snapshot{Requests: s.requests, LastAt: s.lastAt}
}
