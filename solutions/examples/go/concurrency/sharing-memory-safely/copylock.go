// Command copylock copies a mutex three ways: a value receiver, a range
// variable and a function argument. It compiles and runs; go vet's copylocks
// check reports each copy.
package main

import (
	"fmt"
	"sync"
)

type Stats struct {
	mu   sync.Mutex
	hits int // guarded by mu
}

// Hit has a pointer receiver: it locks the caller's mutex.
func (s *Stats) Hit() {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.hits++
}

// Snapshot has a value receiver: it locks a copy, made without the lock held.
func (s Stats) Snapshot() int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.hits
}

func report(s Stats) { fmt.Println("hits:", s.Snapshot()) }

func main() {
	shards := make([]Stats, 4)
	for i := range shards {
		shards[i].Hit()
	}
	total := 0
	for _, s := range shards { // s is a copy of each shard, mutex included
		total += s.Snapshot()
	}
	fmt.Println("total:", total)
	report(shards[0])
}
