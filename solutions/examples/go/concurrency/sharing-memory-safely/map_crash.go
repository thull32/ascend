// Command map_crash writes one map from two goroutines without a lock, each
// goroutine guarded by a deferred recover, to show that the runtime's
// detector ends the process with a fatal error that recover cannot catch.
package main

import (
	"fmt"
	"strconv"
	"sync"
)

func main() {
	hits := map[string]int{}
	var wg sync.WaitGroup
	for w := range 2 {
		wg.Go(func() {
			defer func() {
				if r := recover(); r != nil { // never runs: this is not a panic
					fmt.Println("recovered:", r)
				}
			}()
			for i := range 1_000_000 {
				hits[strconv.Itoa(w*i%100)]++
			}
		})
	}
	wg.Wait()
	fmt.Println(len(hits))
}
