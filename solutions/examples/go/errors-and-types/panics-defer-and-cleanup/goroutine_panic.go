// Command goroutine_panic shows that a panic nobody recovers, in any
// goroutine, ends the whole process, and that main's recover cannot catch it.
package main

import (
	"fmt"
	"time"
)

func refreshCache(prices map[string]int) {
	prices["mug"] = 12 // bug: prices is nil when the config has no cache section
}

func main() {
	defer func() {
		if p := recover(); p != nil { // never runs: the panic is not in main's goroutine
			fmt.Println("recovered in main:", p)
		}
	}()
	go refreshCache(nil)
	time.Sleep(100 * time.Millisecond) // main is busy serving requests
	fmt.Println("main finished")
}
