package main

import (
	"fmt"
	"sync"
)

// Stats counts hits per path. It is meant to be safe for concurrent use.
type Stats struct {
	mu   sync.Mutex
	hits map[string]int
}

// Hit has a value receiver: it locks a copy of the mutex, so two
// concurrent calls do not exclude each other, while the map they both
// write is shared.
func (s Stats) Hit(path string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.hits[path]++
}

func main() {
	s := Stats{hits: map[string]int{}}
	s.Hit("/login")
	fmt.Println(s.hits["/login"]) // 1: the map write "worked"
}
