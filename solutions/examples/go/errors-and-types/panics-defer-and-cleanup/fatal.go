// aux: produces the three unrecoverable fatal errors the lesson shows (run with map, stack or oom; oom under ulimit -v)
// Command fatal shows failures that recover cannot stop: concurrent map
// writes, stack exhaustion, and running out of memory. Each case defers a
// recover that never gets the chance to run.
package main

import (
	"fmt"
	"os"
	"runtime/debug"
	"sync"
)

func depth(n int) int { return depth(n+1) + 1 }

func main() {
	defer func() {
		if p := recover(); p != nil {
			fmt.Println("recovered:", p)
		}
	}()
	switch os.Args[1] {
	case "map":
		m := map[int]int{}
		var wg sync.WaitGroup
		for g := range 4 {
			wg.Go(func() {
				for i := range 1_000_000 {
					m[i%1000] = g
				}
			})
		}
		wg.Wait()
	case "stack":
		debug.SetMaxStack(1 << 20) // 1 MiB instead of the default 1 GB, to fail fast
		depth(0)
	case "oom":
		b := make([]byte, 8<<30) // 8 GiB
		fmt.Println(len(b))
	}
}
