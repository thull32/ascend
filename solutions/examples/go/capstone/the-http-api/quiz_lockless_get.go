package main

import (
	"fmt"
	"sync"
)

type Job struct{ ID, State string }

// Store keeps jobs in memory, behind one mutex.
type Store struct {
	mu   sync.Mutex
	jobs map[string]*Job
}

func (s *Store) Enqueue(id string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.jobs[id] = &Job{ID: id, State: "queued"}
}

// Get only reads, so it takes no lock.
func (s *Store) Get(id string) (Job, bool) {
	j, ok := s.jobs[id]
	if !ok {
		return Job{}, false
	}
	return *j, true
}

func main() {
	s := &Store{jobs: make(map[string]*Job)}
	s.Enqueue("a")
	var wg sync.WaitGroup
	wg.Go(func() {
		for i := range 100_000 {
			s.Enqueue(fmt.Sprint(i))
		}
	})
	wg.Go(func() {
		for range 100_000 {
			s.Get("a")
		}
	})
	wg.Wait()
	fmt.Println("done")
}
