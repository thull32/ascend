// aux: measures an uncontended Lock and Unlock with and without defer
// Command defercost measures an uncontended Lock and Unlock around a map
// increment, with the Unlock deferred and called directly.
package main

import (
	"fmt"
	"sync"
	"testing"
)

type Counts struct {
	mu sync.Mutex
	m  map[string]int // guarded by mu
}

//go:noinline
func (c *Counts) IncDefer(k string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.m[k]++
}

//go:noinline
func (c *Counts) IncDirect(k string) {
	c.mu.Lock()
	c.m[k]++
	c.mu.Unlock()
}

func main() {
	c := &Counts{m: map[string]int{}}
	for range 3 {
		d := testing.Benchmark(func(b *testing.B) {
			for b.Loop() {
				c.IncDefer("login")
			}
		})
		n := testing.Benchmark(func(b *testing.B) {
			for b.Loop() {
				c.IncDirect("login")
			}
		})
		fmt.Printf("defer %.1f ns/op, direct %.1f ns/op\n",
			float64(d.T.Nanoseconds())/float64(d.N), float64(n.T.Nanoseconds())/float64(n.N))
	}
}
