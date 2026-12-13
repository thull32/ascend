// aux: a latency probe that sleeps for a millisecond 200 times, beside n CPU-bound batch goroutines, reporting how late it woke and the runtime's /sched/latencies histogram
package main

import (
	"crypto/sha256"
	"flag"
	"fmt"
	"math"
	"runtime"
	"runtime/metrics"
	"slices"
	"sync"
	"time"
)

// batch hashes until stop is closed: CPU-bound work with no blocking at all.
func batch(stop <-chan struct{}) {
	buf := make([]byte, 4<<10)
	for {
		select {
		case <-stop:
			return
		default:
		}
		for range 50 {
			s := sha256.Sum256(buf)
			buf[0] = s[0]
		}
	}
}

// quantile reads a quantile from a runtime/metrics histogram.
func quantile(h *metrics.Float64Histogram, q float64) time.Duration {
	var total uint64
	for _, c := range h.Counts {
		total += c
	}
	target := uint64(math.Ceil(q * float64(total)))
	var seen uint64
	for i, c := range h.Counts {
		seen += c
		if seen >= target && c > 0 {
			return time.Duration(h.Buckets[i+1] * float64(time.Second)) // upper bound of the bucket
		}
	}
	return 0
}

func diff(a, b *metrics.Float64Histogram) *metrics.Float64Histogram {
	d := &metrics.Float64Histogram{Buckets: b.Buckets, Counts: make([]uint64, len(b.Counts))}
	for i := range b.Counts {
		d.Counts[i] = b.Counts[i] - a.Counts[i]
	}
	return d
}

// batchWorkers is how many CPU-bound batch goroutines may share the process
// with latency-sensitive work: every P but one.
func batchWorkers() int {
	return max(1, runtime.GOMAXPROCS(0)-1)
}

func main() {
	n := flag.Int("batch", 0, "CPU-bound batch goroutines")
	leaveOne := flag.Bool("leave-one", false, "cap the batch at batchWorkers()")
	flag.Parse()
	if *leaveOne {
		*n = min(*n, batchWorkers())
	}
	s := []metrics.Sample{{Name: "/sched/latencies:seconds"}}
	metrics.Read(s)
	h := s[0].Value.Float64Histogram()
	before := &metrics.Float64Histogram{Buckets: h.Buckets, Counts: slices.Clone(h.Counts)} // Read reuses h
	stop := make(chan struct{})
	var wg sync.WaitGroup
	for range *n {
		wg.Go(func() { batch(stop) })
	}
	// The probe: sleep 1 ms, 200 times, and record how late each wake-up is.
	late := make([]time.Duration, 0, 200)
	for range 200 {
		t := time.Now()
		time.Sleep(time.Millisecond)
		late = append(late, time.Since(t)-time.Millisecond)
	}
	close(stop)
	wg.Wait()
	metrics.Read(s)
	d := diff(before, s[0].Value.Float64Histogram())
	slices.Sort(late)
	r := func(x time.Duration) time.Duration { return x.Round(10 * time.Microsecond) }
	fmt.Printf("GOMAXPROCS=%d batch=%-3d probe late p50=%-8v p99=%-8v max=%-8v | /sched/latencies p50<=%-8v p99<=%v\n",
		runtime.GOMAXPROCS(0), *n, r(late[100]), r(late[198]), r(late[199]), r(quantile(d, 0.5)), r(quantile(d, 0.99)))
}
