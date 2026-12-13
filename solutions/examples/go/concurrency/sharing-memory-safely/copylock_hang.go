// Command copylock_hang calls a value-receiver method while another
// goroutine holds the mutex: the copy is taken in the locked state, and
// locking the copy blocks forever.
package main

import (
	"fmt"
	"sync"
	"time"
)

type Stats struct {
	mu   sync.Mutex
	hits int // guarded by mu
}

func (s *Stats) SlowHit() {
	s.mu.Lock()
	defer s.mu.Unlock()
	time.Sleep(10 * time.Millisecond)
	s.hits++
}

func (s Stats) Snapshot() int {
	s.mu.Lock() // locks the copy, which was copied while locked
	defer s.mu.Unlock()
	return s.hits
}

func main() {
	s := &Stats{}
	go s.SlowHit()
	time.Sleep(time.Millisecond) // SlowHit now holds the lock
	fmt.Println(s.Snapshot())
}
