// Command actor compares the two ways to share a map of counters: a goroutine
// that owns the map and serves requests over channels (the proverb taken
// literally), and a mutex next to the map. It measures a mix of nine Gets to
// one Inc from 1 and 4 goroutines. Run it with GOMAXPROCS=4.
package main

import (
	"fmt"
	"runtime"
	"sync"
	"testing"
	"time"
)

// ActorCounts is the habit: a goroutine owns the map, and every access is a
// message to it.
type ActorCounts struct {
	incs chan string
	gets chan getRequest
	done chan struct{}
}

type getRequest struct {
	name  string
	reply chan int
}

func NewActorCounts() *ActorCounts {
	c := &ActorCounts{
		incs: make(chan string),
		gets: make(chan getRequest),
		done: make(chan struct{}),
	}
	go c.loop()
	return c
}

func (c *ActorCounts) loop() {
	counts := make(map[string]int)
	for {
		select {
		case name := <-c.incs:
			counts[name]++
		case r := <-c.gets:
			r.reply <- counts[r.name]
		case <-c.done:
			return
		}
	}
}

func (c *ActorCounts) Inc(name string) { c.incs <- name }

func (c *ActorCounts) Get(name string) int {
	r := getRequest{name: name, reply: make(chan int)}
	c.gets <- r
	return <-r.reply
}

func (c *ActorCounts) Close() { close(c.done) }

// Counts counts events by name. The zero value is ready to use, and a Counts
// is safe for concurrent use.
type Counts struct {
	mu     sync.Mutex
	counts map[string]int // guarded by mu
}

func (c *Counts) Inc(name string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.counts == nil {
		c.counts = make(map[string]int)
	}
	c.counts[name]++
}

func (c *Counts) Get(name string) int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.counts[name]
}

type counter interface {
	Inc(string)
	Get(string) int
}

var names = []string{"login", "logout", "search", "checkout"}

func bench(c counter, goroutines int) time.Duration {
	r := testing.Benchmark(func(b *testing.B) {
		per := b.N/goroutines + 1
		var wg sync.WaitGroup
		for range goroutines {
			wg.Go(func() {
				for i := range per {
					if i%10 == 0 {
						c.Inc(names[i%4])
					} else {
						c.Get(names[i%4])
					}
				}
			})
		}
		wg.Wait()
	})
	return time.Duration(r.NsPerOp())
}

func main() {
	fmt.Printf("GOMAXPROCS=%d, %s, ns per operation (9 Gets : 1 Inc)\n", runtime.GOMAXPROCS(0), runtime.Version())
	for _, g := range []int{1, 4} {
		a := NewActorCounts()
		fmt.Printf("%d goroutine(s): channels %v, mutex %v\n", g, bench(a, g), bench(&Counts{}, g))
		a.Close()
	}
}
