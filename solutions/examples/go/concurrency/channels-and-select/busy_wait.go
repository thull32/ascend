// Command busy_wait measures the CPU a for-select loop burns while it waits
// for nothing, with and without a default case.
package main

import (
	"fmt"
	"syscall"
	"time"
)

func cpuTime() time.Duration {
	var ru syscall.Rusage
	syscall.Getrusage(syscall.RUSAGE_SELF, &ru)
	return time.Duration(ru.Utime.Nano() + ru.Stime.Nano())
}

// pollEvents is the busy-wait: default makes every select return at once.
func pollEvents(events <-chan string, stop <-chan struct{}) {
	for {
		select {
		case e := <-events:
			fmt.Println(e)
		case <-stop:
			return
		default:
		}
	}
}

// waitEvents blocks in select until there is something to do.
func waitEvents(events <-chan string, stop <-chan struct{}) {
	for {
		select {
		case e := <-events:
			fmt.Println(e)
		case <-stop:
			return
		}
	}
}

func measure(name string, loop func(<-chan string, <-chan struct{})) {
	events, stop := make(chan string), make(chan struct{})
	finished := make(chan struct{})
	go func() {
		defer close(finished)
		loop(events, stop)
	}()
	start, cpu := time.Now(), cpuTime()
	time.Sleep(time.Second) // no events arrive
	close(stop)
	<-finished
	fmt.Printf("%s: %v of CPU in %v of waiting\n", name, (cpuTime() - cpu).Round(time.Millisecond), time.Since(start).Round(time.Millisecond))
}

func main() {
	measure("default case", pollEvents)
	measure("blocking select", waitEvents)
}
