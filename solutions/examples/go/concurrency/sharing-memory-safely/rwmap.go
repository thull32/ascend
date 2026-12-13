// aux: measures a read-heavy map behind sync.Mutex, sync.RWMutex and sync.Map at 1, 4 and 16 goroutines
// Command rwmap measures lookups in a 1,000-key map shared by 1, 4 and 16
// goroutines (GOMAXPROCS set to match), behind a sync.Mutex, a sync.RWMutex
// and a sync.Map: all reads; one write in ten; and reads that hold the lock
// for a scan of 64 entries (no sync.Map equivalent).
// Each figure is the median of three runs, in time per operation across all
// goroutines (lower is more throughput).
package main

import (
	"fmt"
	"runtime"
	"slices"
	"sync"
	"testing"
	"time"
)

type store interface {
	get(k int) (int, bool)
	set(k, v int)
}

// scanner is a store whose read can hold its lock for a long time.
type scanner interface {
	scan(k int) int
}

type mutexMap struct {
	mu sync.Mutex
	m  map[int]int
}

func (s *mutexMap) get(k int) (int, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	v, ok := s.m[k]
	return v, ok
}

func (s *mutexMap) scan(k int) int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return sum64(s.m, k)
}

func (s *mutexMap) set(k, v int) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.m[k] = v
}

type rwMap struct {
	mu sync.RWMutex
	m  map[int]int
}

func (s *rwMap) get(k int) (int, bool) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	v, ok := s.m[k]
	return v, ok
}

func (s *rwMap) scan(k int) int {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return sum64(s.m, k)
}

func (s *rwMap) set(k, v int) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.m[k] = v
}

type syncMap struct{ m sync.Map }

func (s *syncMap) get(k int) (int, bool) {
	v, ok := s.m.Load(k)
	if !ok {
		return 0, false
	}
	return v.(int), true
}

func (s *syncMap) set(k, v int) { s.m.Store(k, v) }

const keys = 1000

func sum64(m map[int]int, k int) int {
	t := 0
	for i := range 64 {
		t += m[(k+i)%keys]
	}
	return t
}

func fill(s store) store {
	for k := range keys {
		s.set(k, k)
	}
	return s
}

// run returns the median time per operation across all goroutines.
// writeEvery < 0 means every operation is a scan.
func run(s store, goroutines, writeEvery int) time.Duration {
	var ts []time.Duration
	for range 3 {
		ts = append(ts, once(s, goroutines, writeEvery))
	}
	slices.Sort(ts)
	return ts[1]
}

func once(s store, goroutines, writeEvery int) time.Duration {
	r := testing.Benchmark(func(b *testing.B) {
		per := b.N/goroutines + 1
		var wg sync.WaitGroup
		for g := range goroutines {
			wg.Go(func() {
				k := g * 7919
				for i := range per {
					k = (k + 31) % keys
					if writeEvery < 0 {
						s.(scanner).scan(k)
					} else if writeEvery > 0 && i%writeEvery == 0 {
						s.set(k, i)
					} else {
						s.get(k)
					}
				}
			})
		}
		wg.Wait()
	})
	return time.Duration(r.NsPerOp())
}

func main() {
	fmt.Println(runtime.Version())
	for _, mix := range []struct {
		name       string
		writeEvery int
	}{{"reads only", 0}, {"1 write in 10", 10}, {"reads that scan 64 entries under the lock", -1}} {
		fmt.Println(mix.name)
		for _, g := range []int{1, 4, 16} {
			runtime.GOMAXPROCS(g)
			sm := "     -"
			if mix.writeEvery >= 0 {
				sm = fmt.Sprintf("%6v", run(fill(&syncMap{}), g, mix.writeEvery))
			}
			fmt.Printf("  %2d goroutines: Mutex %6v  RWMutex %6v  sync.Map %s\n", g,
				run(fill(&mutexMap{m: map[int]int{}}), g, mix.writeEvery),
				run(fill(&rwMap{m: map[int]int{}}), g, mix.writeEvery), sm)
		}
	}
}
