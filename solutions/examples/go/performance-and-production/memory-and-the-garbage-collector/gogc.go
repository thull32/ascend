// aux: one workload (32 MiB of pointer-rich live data, 4 workers making 256 MiB of short-lived garbage) under different GOGC and GOMEMLIMIT settings
package main

import (
	"bufio"
	"flag"
	"fmt"
	"hash/fnv"
	"os"
	"runtime"
	"runtime/metrics"
	"strings"
	"sync"
	"syscall"
	"time"
)

type node struct {
	next  *node
	left  *node
	value [2]int64
}

type request struct {
	fields [8]*string
	body   []byte
}

var live []*node

// recent keeps each worker's last request reachable, as a handler's caller
// would, so the request is a real heap allocation.
var recent [4]*request

func peakRSS() string {
	f, err := os.Open("/proc/self/status")
	if err != nil {
		return "?"
	}
	defer f.Close()
	s := bufio.NewScanner(f)
	for s.Scan() {
		if v, ok := strings.CutPrefix(s.Text(), "VmHWM:"); ok {
			return strings.TrimSpace(v)
		}
	}
	return "?"
}

// handle stands in for a request: it allocates 192 bytes of garbage and does
// about a microsecond of work with it.
func handle(w, i int, s *string) uint64 {
	r := &request{body: make([]byte, 112)}
	recent[w] = r
	for j := range r.fields {
		r.fields[j] = s
	}
	r.body[0] = byte(i)
	h := fnv.New64a()
	for range 8 {
		h.Write(r.body)
	}
	return h.Sum64()
}

func main() {
	liveMiB := flag.Int("live", 32, "MiB of live, linked data")
	requests := flag.Int("requests", 1_400_000, "requests of 192 bytes each")
	flag.Parse()
	live = make([]*node, *liveMiB<<15) // linked 32-byte nodes the collector must trace
	for i := range live {
		live[i] = &node{value: [2]int64{int64(i), 0}}
		if i > 0 {
			live[i].next = live[i-1]
		}
	}
	runtime.GC()
	samples := []metrics.Sample{
		{Name: "/cpu/classes/gc/total:cpu-seconds"},
		{Name: "/cpu/classes/gc/mark/idle:cpu-seconds"},
		{Name: "/cpu/classes/user:cpu-seconds"},
		{Name: "/gc/cycles/automatic:gc-cycles"},
		{Name: "/gc/limiter/last-enabled:gc-cycle"},
		{Name: "/gc/heap/live:bytes"},
	}
	read := func() (gc, user float64, cycles uint64) {
		metrics.Read(samples)
		return samples[0].Value.Float64() - samples[1].Value.Float64(), samples[2].Value.Float64(), samples[3].Value.Uint64()
	}
	gc0, user0, cyc0 := read()

	start := time.Now()
	const workers = 4
	var wg sync.WaitGroup
	var sum uint64
	var mu sync.Mutex
	for w := range workers {
		wg.Go(func() {
			s, local := "header", uint64(0)
			for i := w; i < *requests; i += workers {
				local += handle(w, i, &s)
			}
			mu.Lock()
			sum += local
			mu.Unlock()
		})
	}
	wg.Wait()
	wall := time.Since(start)
	gc, user, cycles := read()
	gc, user = gc-gc0, user-user0
	share := 0.0
	if gc+user > 0 {
		share = 100 * gc / (gc + user)
	}
	var ru syscall.Rusage
	syscall.Getrusage(syscall.RUSAGE_SELF, &ru)
	cpu := time.Duration(ru.Utime.Nano() + ru.Stime.Nano())
	fmt.Printf("GOGC=%-4s GOMEMLIMIT=%-7s cycles=%-3d gc-cpu=%4.1f%% process-cpu=%-6v peak-rss=%-10s wall=%v limiter=%d live=%dMiB\n",
		os.Getenv("GOGC"), os.Getenv("GOMEMLIMIT"), cycles-cyc0, share, cpu.Round(10*time.Millisecond), peakRSS(), wall.Round(time.Millisecond), samples[4].Value.Uint64(), samples[5].Value.Uint64()>>20)
	runtime.KeepAlive(sum)
}
