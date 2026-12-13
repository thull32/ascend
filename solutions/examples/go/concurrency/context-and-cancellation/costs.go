// aux: what deriving, checking and cancelling contexts costs, and how long a cancellation takes to reach N waiting goroutines
package main

import (
	"context"
	"fmt"
	"slices"
	"sync"
	"testing"
	"time"
)

type key int

var sinkErr error
var sinkAny any

func chain(depth int) context.Context {
	ctx := context.Background()
	for i := range depth {
		ctx = context.WithValue(ctx, key(i), i)
	}
	return ctx
}

func main() {
	parent, stop := context.WithCancel(context.Background())
	defer stop()
	benchmarks := []struct {
		name string
		f    func(b *testing.B)
	}{
		{"WithCancel + cancel", func(b *testing.B) {
			for range b.N {
				_, cancel := context.WithCancel(parent)
				cancel()
			}
		}},
		{"WithTimeout + cancel", func(b *testing.B) {
			for range b.N {
				_, cancel := context.WithTimeout(parent, time.Minute)
				cancel()
			}
		}},
		{"WithValue", func(b *testing.B) {
			for i := range b.N {
				sinkAny = context.WithValue(parent, key(0), i)
			}
		}},
		{"Value, found 1 level up", func(b *testing.B) {
			ctx := chain(1)
			for range b.N {
				sinkAny = ctx.Value(key(0))
			}
		}},
		{"Value, found 20 levels up", func(b *testing.B) {
			ctx := chain(20)
			for range b.N {
				sinkAny = ctx.Value(key(0))
			}
		}},
		{"ctx.Err() on a live context", func(b *testing.B) {
			ctx, cancel := context.WithCancel(parent)
			defer cancel()
			for range b.N {
				sinkErr = ctx.Err()
			}
		}},
		{"select on ctx.Done() with default", func(b *testing.B) {
			ctx, cancel := context.WithCancel(parent)
			defer cancel()
			n := 0
			for range b.N {
				select {
				case <-ctx.Done():
				default:
					n++
				}
			}
			sinkAny = n
		}},
	}
	for _, bm := range benchmarks {
		r := testing.Benchmark(bm.f)
		fmt.Printf("%-36s %7.1f ns/op %4d B/op %2d allocs/op\n", bm.name, float64(r.T.Nanoseconds())/float64(r.N), r.AllocedBytesPerOp(), r.AllocsPerOp())
	}

	// Propagation: n goroutines each wait on their own child of root; how
	// long from cancel() until the last of them has woken up?
	for _, n := range []int{1, 100, 10_000} {
		var lags []time.Duration
		for range 7 {
			root, cancel := context.WithCancel(context.Background())
			var ready, woke sync.WaitGroup
			for range n {
				ready.Add(1)
				woke.Add(1)
				go func() {
					ctx, cancel := context.WithCancel(root)
					defer cancel()
					ready.Done()
					<-ctx.Done()
					woke.Done()
				}()
			}
			ready.Wait()
			start := time.Now()
			cancel()
			woke.Wait()
			lags = append(lags, time.Since(start))
		}
		slices.Sort(lags)
		fmt.Printf("cancel reaches %6d waiting goroutines: median %v (min %v, max %v)\n", n, lags[3].Round(time.Microsecond), lags[0].Round(time.Microsecond), lags[6].Round(time.Microsecond))
	}
}
