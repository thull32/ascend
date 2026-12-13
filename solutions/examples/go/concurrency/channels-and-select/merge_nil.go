// Command merge_nil merges two channels in one goroutine with select, and
// disables each input's case by setting it to nil once it is closed.
package main

import "fmt"

// merge forwards every value from a and b to the returned channel, in the
// order they arrive, and closes it once both inputs are closed. (A done case
// is left out to keep the point visible; the pipeline example has one.)
func merge(a, b <-chan int) <-chan int {
	out := make(chan int)
	go func() {
		defer close(out)
		for a != nil || b != nil {
			select {
			case v, ok := <-a:
				if !ok {
					a = nil // closed: a nil channel is never ready, so this case is off
					continue
				}
				out <- v
			case v, ok := <-b:
				if !ok {
					b = nil
					continue
				}
				out <- v
			}
		}
	}()
	return out
}

func send(vs ...int) <-chan int {
	ch := make(chan int)
	go func() {
		defer close(ch)
		for _, v := range vs {
			ch <- v
		}
	}()
	return ch
}

func main() {
	sum, n := 0, 0
	for v := range merge(send(1, 2, 3), send(10, 20)) {
		sum += v
		n++
	}
	fmt.Println(n, "values, sum", sum)
}
