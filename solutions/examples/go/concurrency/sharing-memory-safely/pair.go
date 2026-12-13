// Command pair keeps a request count and the time of the last request, first
// as two atomics and then under one mutex, with four goroutines recording and
// one taking snapshots, and counts the snapshots in which the two disagree.
// Time is a logical clock here: record n happens at time n, so a consistent
// snapshot has last == count. Run it with GOMAXPROCS=4.
package main

import (
	"fmt"
	"sync"
	"sync/atomic"
)

// AtomicStats is the habit: each field is safe on its own.
type AtomicStats struct {
	count atomic.Int64
	last  atomic.Int64 // the time of the latest request
}

func (s *AtomicStats) Record() {
	n := s.count.Add(1)
	s.last.Store(n) // another Record may have run between these two lines
}

func (s *AtomicStats) Snapshot() (count, last int64) {
	return s.count.Load(), s.last.Load()
}

// Stats keeps the two fields under one lock, because they change together.
type Stats struct {
	mu    sync.Mutex
	count int64 // guarded by mu
	last  int64 // guarded by mu; the time of the request that made count
}

func (s *Stats) Record() {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.count++
	s.last = s.count
}

func (s *Stats) Snapshot() (count, last int64) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.count, s.last
}

type stats interface {
	Record()
	Snapshot() (int64, int64)
}

func run(s stats) (bad, total int) {
	var wg sync.WaitGroup
	for range 4 {
		wg.Go(func() {
			for range 1_000_000 {
				s.Record()
			}
		})
	}
	done := make(chan struct{})
	go func() { wg.Wait(); close(done) }()
	for {
		select {
		case <-done:
			return bad, total
		default:
		}
		if c, l := s.Snapshot(); c != l {
			bad++
		}
		total++
	}
}

func main() {
	bad, total := run(&AtomicStats{})
	fmt.Printf("two atomics: %d of %d snapshots inconsistent\n", bad, total)
	bad, total = run(&Stats{})
	fmt.Printf("one mutex:   %d of %d snapshots inconsistent\n", bad, total)
}
