// Command unbounded measures one go statement per input item against the same
// loop with errgroup's SetLimit: 20,000 items, each holding a 4 KiB buffer
// while it waits 50ms on a fake downstream. It reports how many calls the
// downstream saw at once, the memory obtained from the OS and the wall time.
// Run it with GOMAXPROCS=4.
package main

import (
	"context"
	"fmt"
	"runtime"
	"sync"
	"sync/atomic"
	"time"

	"golang.org/x/sync/errgroup"
)

var inFlight, peak atomic.Int64

// call stands in for a request to a downstream service.
func call(ctx context.Context, item int) error {
	n := inFlight.Add(1)
	defer inFlight.Add(-1)
	for p := peak.Load(); n > p && !peak.CompareAndSwap(p, n); p = peak.Load() {
	}
	buf := make([]byte, 4<<10) // the request it is holding
	buf[0] = byte(item)
	time.Sleep(50 * time.Millisecond)
	runtime.KeepAlive(buf)
	return ctx.Err()
}

func unbounded(ctx context.Context, items []int) {
	var wg sync.WaitGroup
	for _, it := range items {
		wg.Go(func() { call(ctx, it) })
	}
	wg.Wait()
}

func bounded(ctx context.Context, items []int) error {
	g, ctx := errgroup.WithContext(ctx)
	g.SetLimit(200)
	for _, it := range items {
		g.Go(func() error { return call(ctx, it) })
	}
	return g.Wait()
}

func measure(name string, f func()) {
	peak.Store(0)
	var m0, m1 runtime.MemStats
	runtime.ReadMemStats(&m0)
	start := time.Now()
	f()
	took := time.Since(start)
	runtime.ReadMemStats(&m1)
	fmt.Printf("%-9s downstream saw %6d calls at once; memory from the OS +%4d MiB; took %v\n",
		name, peak.Load(), (m1.Sys-m0.Sys)>>20, took.Round(10*time.Millisecond))
}

func main() {
	items := make([]int, 20_000)
	ctx := context.Background()
	measure("bounded", func() { bounded(ctx, items) })
	measure("unbounded", func() { unbounded(ctx, items) })
}
