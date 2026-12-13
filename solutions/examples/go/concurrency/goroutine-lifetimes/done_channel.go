package main

import "fmt"

// numbers sends 0, 1, 2, ... on the channel it returns, until done is closed.
// It is the only sender on out, so it is the one that closes it.
func numbers(done <-chan struct{}) <-chan int {
	out := make(chan int)
	go func() {
		defer close(out)
		for i := 0; ; i++ {
			select {
			case out <- i:
			case <-done:
				return
			}
		}
	}()
	return out
}

func main() {
	done := make(chan struct{})
	defer close(done) // the receiver created done, so the receiver closes it
	for v := range numbers(done) {
		if v == 3 {
			break
		}
		fmt.Println(v)
	}
}
