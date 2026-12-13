// aux: goroutines left behind by a channel generator against an iter.Seq when the consumer stops early
// Command generators measures what a goroutine-and-channel generator leaves
// behind when its consumer stops early, against an iter.Seq iterator.
package main

import (
	"fmt"
	"iter"
	"runtime"
	"time"
)

// countTo is the Python generator transliterated: a goroutine feeds a channel.
func countTo(n int) <-chan int {
	out := make(chan int)
	go func() {
		defer close(out)
		for i := range n {
			out <- i
		}
	}()
	return out
}

// CountTo is the same sequence as an iterator: no goroutine, no channel.
func CountTo(n int) iter.Seq[int] {
	return func(yield func(int) bool) {
		for i := range n {
			if !yield(i) {
				return
			}
		}
	}
}

func firstOver(seq <-chan int, limit int) int {
	for v := range seq {
		if v > limit {
			return v // the producer is parked on its next send, forever
		}
	}
	return -1
}

func FirstOver(seq iter.Seq[int], limit int) int {
	for v := range seq {
		if v > limit {
			return v // yield returns false; CountTo returns
		}
	}
	return -1
}

func main() {
	before := runtime.NumGoroutine()
	for range 1000 {
		firstOver(countTo(1_000_000), 10)
	}
	time.Sleep(100 * time.Millisecond)
	fmt.Println("channel generator, goroutines left:", runtime.NumGoroutine()-before)

	before = runtime.NumGoroutine()
	for range 1000 {
		FirstOver(CountTo(1_000_000), 10)
	}
	time.Sleep(100 * time.Millisecond)
	fmt.Println("iter.Seq, goroutines left:", runtime.NumGoroutine()-before)
}
