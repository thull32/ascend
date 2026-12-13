// Package loop is the loopclosure example: go vet reports the captured loop
// variable when the module says go 1.21, and nothing when it says go 1.22 or
// later, because each iteration now has its own v.
package loop

import "sync"

// Sum adds the values concurrently.
func Sum(vals []int) int {
	var mu sync.Mutex
	var wg sync.WaitGroup
	total := 0
	for _, v := range vals {
		wg.Add(1)
		go func() {
			defer wg.Done()
			mu.Lock()
			total += v
			mu.Unlock()
		}()
	}
	wg.Wait()
	return total
}
