// aux: measures what a leaked goroutine retains; the lesson shows its numbers and its goroutine profiles
// Command leak_retention measures what a leaked goroutine retains: 10,000 leaked senders with an
// empty body, then with a 64 KiB body each. With a profile name and debug level as arguments
// ("goroutine 1", "goroutineleak 2") it then prints that profile.
package main

import (
	"fmt"
	"os"
	"runtime"
	"runtime/pprof"
	"strconv"
	"time"
)

type response struct{ body []byte }

// fetchFirst returns the first of two responses and abandons the other sender.
func fetchFirst(size int) *response {
	ch := make(chan *response)
	for range 2 {
		go func() {
			r := &response{body: make([]byte, size)}
			ch <- r // the loser blocks here forever, holding r
		}()
	}
	return <-ch
}

func measure() (heap, stack, sys uint64) {
	runtime.GC()
	runtime.GC()
	var m runtime.MemStats
	runtime.ReadMemStats(&m)
	return m.HeapAlloc, m.StackInuse, m.Sys
}

func main() {
	const calls = 10_000
	for _, size := range []int{0, 64 << 10} {
		h0, s0, y0 := measure()
		g0 := runtime.NumGoroutine()
		for range calls {
			fetchFirst(size)
		}
		time.Sleep(100 * time.Millisecond)
		h1, s1, y1 := measure()
		leaked := runtime.NumGoroutine() - g0
		fmt.Printf("body %6d B: leaked %d goroutines; per goroutine: heap %.1f KiB, stack %.1f KiB, from OS %.1f KiB\n",
			size, leaked,
			float64(h1-h0)/float64(leaked)/1024,
			float64(s1-s0)/float64(leaked)/1024,
			float64(y1-y0)/float64(leaked)/1024)
	}
	if len(os.Args) > 2 {
		debug, err := strconv.Atoi(os.Args[2])
		if err != nil {
			panic(err)
		}
		pprof.Lookup(os.Args[1]).WriteTo(os.Stdout, debug)
	}
}
