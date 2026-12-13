// aux: heap still reachable after 100,000 derived contexts of a long-lived parent, with and without cancel
package main

import (
	"context"
	"fmt"
	"runtime"
	"time"
)

func heapMiB() float64 {
	runtime.GC()
	runtime.GC()
	var m runtime.MemStats
	runtime.ReadMemStats(&m)
	return float64(m.HeapAlloc) / (1 << 20)
}

func main() {
	// The parent lives as long as the process, like a server's base context.
	parent, stop := context.WithCancel(context.Background())
	defer stop()
	const n = 100_000
	for _, v := range []struct {
		name   string
		derive func() (context.Context, context.CancelFunc)
		call   bool
	}{
		{"WithCancel, cancel called", func() (context.Context, context.CancelFunc) { return context.WithCancel(parent) }, true},
		{"WithCancel, cancel never called", func() (context.Context, context.CancelFunc) { return context.WithCancel(parent) }, false},
		{"WithTimeout(1h), cancel called", func() (context.Context, context.CancelFunc) { return context.WithTimeout(parent, time.Hour) }, true},
		{"WithTimeout(1h), cancel never called", func() (context.Context, context.CancelFunc) { return context.WithTimeout(parent, time.Hour) }, false},
	} {
		before := heapMiB()
		for range n {
			ctx, cancel := v.derive()
			_ = ctx.Err() // "use" the context, then drop it
			if v.call {
				cancel()
			}
		}
		fmt.Printf("%-38s %6.1f MiB still reachable\n", v.name+":", heapMiB()-before)
	}
}
