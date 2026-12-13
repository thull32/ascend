// Command loop_exit shows the break that leaves a select instead of the loop
// around it, and the two ways out of a for-select loop.
package main

import "fmt"

// forward copies jobs to out until stop is closed. It never stops: break
// leaves the select, and the loop goes round again.
func forward(jobs <-chan string, out chan<- string, stop <-chan struct{}) {
	for {
		select {
		case j := <-jobs:
			out <- j
		case <-stop:
			fmt.Println("stopping")
			break
		}
	}
}

// forwardReturn is the usual fix: the loop is the whole function, so return.
func forwardReturn(jobs <-chan string, out chan<- string, stop <-chan struct{}) {
	for {
		select {
		case j := <-jobs:
			out <- j
		case <-stop:
			return
		}
	}
}

// forwardLabelled is the fix when work follows the loop: break a label.
func forwardLabelled(jobs <-chan string, out chan<- string, stop <-chan struct{}) int {
	n := 0
loop:
	for {
		select {
		case j := <-jobs:
			out <- j
			n++
		case <-stop:
			break loop
		}
	}
	fmt.Println("forwarded", n)
	return n
}

func main() {
	stop := make(chan struct{})
	close(stop)
	forwardReturn(nil, nil, stop)
	forwardLabelled(nil, nil, stop)
	_ = forward
}
