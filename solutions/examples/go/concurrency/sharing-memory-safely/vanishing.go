// Command vanishing publishes a configuration from one goroutine and reads it
// from another, first through a plain pointer (a "benign" race: a pointer is
// one word, what could go wrong?) and then through an atomic.Pointer, and
// counts how often the reader saw each version.
package main

import (
	"fmt"
	"sync/atomic"
)

type Config struct{ Version int }

var (
	v1, v2 = &Config{Version: 1}, &Config{Version: 2}

	plain   = v1                   // written and read with no synchronisation
	current atomic.Pointer[Config] // written and read atomically
)

// publishPlain keeps switching the plain pointer between two versions.
func publishPlain() {
	for i := 0; ; i++ {
		if i%2 == 0 {
			plain = v1
		} else {
			plain = v2
		}
	}
}

// publishAtomic does the same through the atomic pointer.
func publishAtomic() {
	for i := 0; ; i++ {
		if i%2 == 0 {
			current.Store(v1)
		} else {
			current.Store(v2)
		}
	}
}

func main() {
	go publishPlain()
	seen := map[int]int{}
	for range 100_000_000 {
		seen[plain.Version]++
	}
	fmt.Println("plain pointer:  ", seen)

	current.Store(v1)
	go publishAtomic()
	seen = map[int]int{}
	for range 100_000_000 {
		seen[current.Load().Version]++
	}
	fmt.Println("atomic.Pointer: ", seen)
}
