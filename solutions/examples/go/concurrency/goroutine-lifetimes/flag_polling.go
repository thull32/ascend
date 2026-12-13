// aux: measures the CPU cost of polling a stop flag against waiting on a channel; the lesson shows its numbers
// Command flag_polling measures the CPU cost of 1,000 goroutines polling a stop flag every 10 ms
// against 1,000 waiting on a channel with a one-minute ticker. Run it with GOMAXPROCS=4.
package main

import (
	"fmt"
	"sync"
	"sync/atomic"
	"syscall"
	"time"
)

func cpu() time.Duration {
	var r syscall.Rusage
	syscall.Getrusage(syscall.RUSAGE_SELF, &r)
	return time.Duration(r.Utime.Nano() + r.Stime.Nano())
}

func main() {
	const n, window = 1000, 2 * time.Second
	var wg sync.WaitGroup

	var stop atomic.Bool
	c0 := cpu()
	for range n {
		wg.Go(func() {
			for !stop.Load() {
				time.Sleep(10 * time.Millisecond)
			}
		})
	}
	time.Sleep(window)
	c1 := cpu()
	stop.Store(true)
	wg.Wait()
	fmt.Printf("polling a flag every 10ms: %v CPU over %v (%.0f%% of one core)\n", (c1 - c0).Round(time.Millisecond), window, 100*float64(c1-c0)/float64(window))

	done := make(chan struct{})
	c2 := cpu()
	for range n {
		wg.Go(func() {
			t := time.NewTicker(time.Minute)
			defer t.Stop()
			for {
				select {
				case <-done:
					return
				case <-t.C:
				}
			}
		})
	}
	time.Sleep(window)
	c3 := cpu()
	close(done)
	wg.Wait()
	fmt.Printf("waiting on a channel:       %v CPU over %v (%.0f%% of one core)\n", (c3 - c2).Round(time.Millisecond), window, 100*float64(c3-c2)/float64(window))
}
