// aux: how often a select loop picks a closed channel's case when the variable is never set to nil
package main

import (
	"fmt"
	"time"
)

func main() {
	a, b := make(chan int), make(chan int)
	close(a) // a has finished; b is quiet for 100 ms
	go func() { time.Sleep(100 * time.Millisecond); close(b) }()
	spins := 0
	aDone, bDone := false, false
	for !aDone || !bDone {
		select {
		case _, ok := <-a: // a is closed, so this case is ready on every iteration
			if !ok {
				aDone = true
				spins++
				continue
			}
		case _, ok := <-b:
			if !ok {
				bDone = true
				continue
			}
		}
	}
	fmt.Println("iterations on the closed channel in 100ms:", spins)
}
