// aux: measures sequential code against one errgroup goroutine per task, for the lesson's break-even table
// Command sequential measures when fanning out pays: eight tasks of a given
// CPU cost, run in a plain loop and with one errgroup goroutine each.
// Run it with GOMAXPROCS=4.
package main

import (
	"fmt"
	"runtime"
	"testing"
	"time"

	"golang.org/x/sync/errgroup"
)

var sink [8]uint64

// spin does about d of CPU work.
func spin(i int, d time.Duration) {
	x := uint64(i)
	for start := time.Now(); time.Since(start) < d; {
		for range 100 {
			x = x*6364136223846793005 + 1442695040888963407
		}
	}
	sink[i] = x
}

func sequential(d time.Duration) {
	for i := range 8 {
		spin(i, d)
	}
}

func fannedOut(d time.Duration) {
	var g errgroup.Group
	for i := range 8 {
		g.Go(func() error { spin(i, d); return nil })
	}
	g.Wait()
}

func main() {
	fmt.Printf("GOMAXPROCS=%d, 8 tasks\n", runtime.GOMAXPROCS(0))
	for _, d := range []time.Duration{0, time.Microsecond, 10 * time.Microsecond, 100 * time.Microsecond} {
		s := testing.Benchmark(func(b *testing.B) {
			for b.Loop() {
				sequential(d)
			}
		})
		f := testing.Benchmark(func(b *testing.B) {
			for b.Loop() {
				fannedOut(d)
			}
		})
		fmt.Printf("task %6v: sequential %9v  errgroup %9v\n", d,
			time.Duration(s.NsPerOp()), time.Duration(f.NsPerOp()))
	}
}
