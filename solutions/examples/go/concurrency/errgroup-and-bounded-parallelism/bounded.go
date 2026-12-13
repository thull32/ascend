// Command bounded runs the same job three ways with at most k at a time
// (errgroup with SetLimit, a buffered-channel semaphore, a fixed worker pool)
// and measures, for each: the overhead per task when the task does almost
// nothing, wall time when each task waits 1ms like a network call, the most
// goroutines alive at once, and heap allocations per task.
// Run it with GOMAXPROCS=4.
package main

import (
	"context"
	"errors"
	"fmt"
	"runtime"
	"slices"
	"sync"
	"sync/atomic"
	"time"

	"golang.org/x/sync/errgroup"
)

var (
	sleep    time.Duration // 0: CPU-trivial task; otherwise a fake network wait
	sample   bool          // record the goroutine high-water mark (slows tasks)
	peakSeen atomic.Int64
)

func work(ctx context.Context, n int) (int, error) {
	if sample {
		g := int64(runtime.NumGoroutine())
		for {
			p := peakSeen.Load()
			if g <= p || peakSeen.CompareAndSwap(p, g) {
				break
			}
		}
	}
	if sleep > 0 {
		time.Sleep(sleep)
	}
	return n * n, ctx.Err()
}

// withErrgroup: one goroutine per task, at most k alive; Go blocks the loop
// while k are running. First error cancels ctx; Wait returns it.
func withErrgroup(ctx context.Context, items []int, k int) ([]int, error) {
	g, ctx := errgroup.WithContext(ctx)
	g.SetLimit(k)
	out := make([]int, len(items))
	for i, it := range items {
		g.Go(func() error {
			v, err := work(ctx, it)
			out[i] = v
			return err
		})
	}
	return out, g.Wait()
}

// withSemaphore: one goroutine per task, acquired before go so that at most
// k exist. No cancellation: every error is collected and joined.
func withSemaphore(ctx context.Context, items []int, k int) ([]int, error) {
	sem := make(chan struct{}, k)
	out := make([]int, len(items))
	errs := make([]error, len(items))
	var wg sync.WaitGroup
	for i, it := range items {
		sem <- struct{}{} // blocks while k tasks are running
		wg.Go(func() {
			defer func() { <-sem }()
			out[i], errs[i] = work(ctx, it)
		})
	}
	wg.Wait()
	return out, errors.Join(errs...)
}

// withWorkerPool: k long-lived goroutines read indices from a channel.
func withWorkerPool(ctx context.Context, items []int, k int) ([]int, error) {
	jobs := make(chan int)
	out := make([]int, len(items))
	errs := make([]error, len(items))
	var wg sync.WaitGroup
	for range k {
		wg.Go(func() {
			for i := range jobs { // ends when jobs is closed
				out[i], errs[i] = work(ctx, items[i])
			}
		})
	}
	for i := range items {
		jobs <- i // blocks until a worker is free
	}
	close(jobs)
	wg.Wait()
	return out, errors.Join(errs...)
}

type shape struct {
	name string
	run  func(context.Context, []int, int) ([]int, error)
}

func median(ds []time.Duration) time.Duration {
	slices.Sort(ds)
	return ds[len(ds)/2]
}

func main() {
	shapes := []shape{{"errgroup+SetLimit", withErrgroup}, {"semaphore channel", withSemaphore}, {"worker pool", withWorkerPool}}
	ctx := context.Background()
	fmt.Printf("GOMAXPROCS=%d, %s\n", runtime.GOMAXPROCS(0), runtime.Version())
	for _, s := range shapes {
		// Overhead: 200,000 trivial tasks, k = 4; median of 7 runs.
		items := make([]int, 200_000)
		var ts []time.Duration
		var allocs uint64
		for r := range 7 {
			var m0, m1 runtime.MemStats
			runtime.ReadMemStats(&m0)
			start := time.Now()
			s.run(ctx, items, 4)
			ts = append(ts, time.Since(start))
			runtime.ReadMemStats(&m1)
			if r == 0 {
				allocs = m1.Mallocs - m0.Mallocs
			}
		}
		perTask := median(ts) / time.Duration(len(items))

		// I/O-shaped: 2,000 tasks that each wait 1ms, k = 50; median of 5.
		sleep = time.Millisecond
		ts = ts[:0]
		for range 5 {
			start := time.Now()
			s.run(ctx, make([]int, 2_000), 50)
			ts = append(ts, time.Since(start))
		}
		wall := median(ts)

		// Goroutine high-water mark, k = 50.
		sample, peakSeen = true, atomic.Int64{}
		base := runtime.NumGoroutine()
		s.run(ctx, make([]int, 2_000), 50)
		sample, sleep = false, 0

		fmt.Printf("%-18s %4d ns/task  %5.2f allocs/task  1ms tasks: %v  peak goroutines: %d\n",
			s.name, perTask.Nanoseconds(), float64(allocs)/float64(len(items)),
			wall.Round(100*time.Microsecond), peakSeen.Load()-int64(base))
	}
}
