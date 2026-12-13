// Command racy has a data race that happens only when more than one worker
// runs: run it under -race with 1 worker and then with 2.
package main

import (
	"fmt"
	"os"
	"strconv"
	"sync"
)

type Stats struct {
	mu     sync.Mutex
	hits   int // guarded by mu
	misses int // guarded by mu
}

func (s *Stats) Hit() {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.hits++
}

func (s *Stats) Miss() {
	s.misses++ // forgot the lock
}

func main() {
	workers, _ := strconv.Atoi(os.Args[1])
	s := &Stats{}
	var wg sync.WaitGroup
	for w := range workers {
		wg.Go(func() {
			for i := range 100_000 {
				if (i+w)%10 == 0 {
					s.Miss()
				} else {
					s.Hit()
				}
			}
		})
	}
	wg.Wait()
	fmt.Println("hits", s.hits, "misses", s.misses)
}
