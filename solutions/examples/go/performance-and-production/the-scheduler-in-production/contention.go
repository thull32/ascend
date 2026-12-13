// aux: g goroutines update a map behind one mutex or 16 sharded ones, or read a table behind an RWMutex or an atomic snapshot, reporting per-operation latency and the runtime's mutex wait time
package main

import (
	"flag"
	"fmt"
	"hash/maphash"
	"os"
	"runtime"
	"runtime/metrics"
	"runtime/pprof"
	"runtime/trace"
	"slices"
	"strconv"
	"sync"
	"sync/atomic"
	"time"
)

// Counter is the habit: one lock around one map.
type Counter struct {
	mu   sync.Mutex
	hits map[string]int
}

func (c *Counter) Inc(key string) {
	c.mu.Lock()
	c.hits[key]++
	c.mu.Unlock()
}

// ShardedCounter spreads keys over 16 locks, so goroutines working on
// different keys rarely meet.
type ShardedCounter struct {
	seed   maphash.Seed
	shards [16]struct {
		mu   sync.Mutex
		hits map[string]int
		_    [48]byte // 8 + 8 + 48: each shard fills its own 64-byte cache line
	}
}

func NewShardedCounter() *ShardedCounter {
	c := &ShardedCounter{seed: maphash.MakeSeed()}
	for i := range c.shards {
		c.shards[i].hits = make(map[string]int)
	}
	return c
}

func (c *ShardedCounter) Inc(key string) {
	s := &c.shards[maphash.String(c.seed, key)%uint64(len(c.shards))]
	s.mu.Lock()
	s.hits[key]++
	s.mu.Unlock()
}

// Routes is a read-mostly table: every request reads it, a deploy writes it.
type Routes struct {
	mu sync.RWMutex
	m  map[string]int
}

func (r *Routes) Lookup(key string) int {
	r.mu.RLock() // every reader writes the RWMutex's reader count
	defer r.mu.RUnlock()
	return r.m[key]
}

// SnapshotRoutes replaces the whole map on every write; readers only load a pointer.
type SnapshotRoutes struct {
	m atomic.Pointer[map[string]int]
}

func (r *SnapshotRoutes) Lookup(key string) int {
	return (*r.m.Load())[key]
}

// Replace installs a new table (never modify one that has been stored):
// readers holding the old map keep a consistent view.
func (r *SnapshotRoutes) Replace(m map[string]int) {
	r.m.Store(&m)
}

func mutexWait() float64 {
	s := []metrics.Sample{{Name: "/sync/mutex/wait/total:seconds"}}
	metrics.Read(s)
	return s[0].Value.Float64()
}

func main() {
	g := flag.Int("g", 4, "goroutines")
	mode := flag.String("mode", "mutex", "mutex, sharded, rwmutex-read or snapshot-read")
	traceFile := flag.String("trace", "", "write an execution trace to this file")
	mutexFile := flag.String("mutexprofile", "", "write a mutex profile to this file")
	flag.Parse()
	if *mutexFile != "" {
		runtime.SetMutexProfileFraction(1) // record every contention event: fine for a test, too much for production
		defer func() {
			f, _ := os.Create(*mutexFile)
			pprof.Lookup("mutex").WriteTo(f, 0)
			f.Close()
		}()
	}
	if *traceFile != "" {
		f, _ := os.Create(*traceFile)
		trace.Start(f)
		defer func() { trace.Stop(); f.Close() }()
	}
	const ops = 400_000
	keys := make([]string, 1024)
	for i := range keys {
		keys[i] = "route-" + strconv.Itoa(i)
	}
	single := &Counter{hits: make(map[string]int)}
	shards := NewShardedCounter()
	table := make(map[string]int, len(keys))
	for i, k := range keys {
		table[k] = i
	}
	rw := &Routes{m: table}
	snap := &SnapshotRoutes{}
	snap.Replace(table)
	var inc func(string)
	switch *mode {
	case "mutex":
		inc = single.Inc
	case "sharded":
		inc = shards.Inc
	case "rwmutex-read":
		inc = func(k string) { rw.Lookup(k) }
	case "snapshot-read":
		inc = func(k string) { snap.Lookup(k) }
	}
	lat := make([]time.Duration, ops)
	per := ops / *g
	wait0 := mutexWait()
	start := time.Now()
	var wg sync.WaitGroup
	for w := range *g {
		wg.Go(func() {
			for i := w * per; i < (w+1)*per; i++ {
				t := time.Now()
				inc(keys[i%len(keys)])
				lat[i] = time.Since(t)
			}
		})
	}
	wg.Wait()
	wall := time.Since(start)
	lat = lat[:per**g]
	slices.Sort(lat)
	q := func(p float64) time.Duration { return lat[int(p*float64(len(lat)-1))] }
	us := func(d time.Duration) float64 { return float64(d) / 1e3 }
	fmt.Printf("GOMAXPROCS=%d %-13s g=%-4d %5.1f Mops/s  p50=%6.2fµs p99=%8.2fµs p99.9=%8.2fµs mutex wait %.2fs\n",
		runtime.GOMAXPROCS(0), *mode, *g, float64(len(lat))/wall.Seconds()/1e6, us(q(0.5)), us(q(0.99)), us(q(0.999)), mutexWait()-wait0)
}
