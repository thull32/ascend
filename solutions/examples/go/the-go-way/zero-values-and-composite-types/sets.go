// aux: measures the heap of a set as map[string]bool against map[string]struct{}; the lesson shows its numbers
// Command sets builds a set of one million keys both ways and reports the
// live heap each map adds, the keys themselves excluded.
package main

import (
	"fmt"
	"runtime"
	"strconv"
)

func live() uint64 {
	runtime.GC()
	var m runtime.MemStats
	runtime.ReadMemStats(&m)
	return m.HeapAlloc
}

func main() {
	keys := make([]string, 1_000_000)
	for i := range keys {
		keys[i] = "user-" + strconv.Itoa(i)
	}

	before := live()
	bools := make(map[string]bool)
	for _, k := range keys {
		bools[k] = true
	}
	fmt.Printf("map[string]bool:     %.1f MiB\n", float64(live()-before)/(1<<20))
	runtime.KeepAlive(bools)
	bools = nil

	before = live()
	empties := make(map[string]struct{})
	for _, k := range keys {
		empties[k] = struct{}{}
	}
	fmt.Printf("map[string]struct{}: %.1f MiB\n", float64(live()-before)/(1<<20))
	runtime.KeepAlive(empties)
	runtime.KeepAlive(keys)
}
