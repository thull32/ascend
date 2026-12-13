// aux: the send timings, unbuffered against a buffer of 3, shown in the rendezvous section
// Command handoff prints when each send returns, for one worker that takes
// 10ms per job, with an unbuffered channel and with a buffer of 3.
package main

import (
	"fmt"
	"time"
)

func run(capacity int) {
	jobs := make(chan int, capacity)
	start := time.Now()
	at := func() time.Duration { return time.Since(start).Round(5 * time.Millisecond) }
	go func() { // the worker
		for j := range jobs {
			time.Sleep(10 * time.Millisecond) // the work
			_ = j
		}
	}()
	for j := 1; j <= 3; j++ {
		jobs <- j
		fmt.Printf("  send %d returned at %v\n", j, at())
	}
	close(jobs)
}

func main() {
	fmt.Println("unbuffered:")
	run(0)
	fmt.Println("capacity 3:")
	run(3)
}
