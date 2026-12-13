// aux: the workload behind the race detector's measured slowdown and memory factor
// Command racecost is a small, race-free workload for measuring what -race
// costs: four goroutines each count 500,000 words into a shared map under a
// mutex and keep every hundredth word in a slice of their own.
package main

import (
	"fmt"
	"strconv"
	"sync"
)

type Counts struct {
	mu     sync.Mutex
	counts map[string]int // guarded by mu
}

func (c *Counts) Add(w string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.counts[w]++
}

func main() {
	c := &Counts{counts: make(map[string]int)}
	kept := make([][]string, 4)
	var wg sync.WaitGroup
	for g := range 4 {
		wg.Go(func() {
			for i := range 500_000 {
				w := "word" + strconv.Itoa((i*7+g)%10_000)
				c.Add(w)
				if i%100 == 0 {
					kept[g] = append(kept[g], w)
				}
			}
		})
	}
	wg.Wait()
	fmt.Println(len(c.counts), len(kept[0]))
}
