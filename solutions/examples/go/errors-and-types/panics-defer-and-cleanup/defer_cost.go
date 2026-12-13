// aux: measures a deferred unlock against a direct one, and a defer the compiler cannot open-code; the lesson shows its numbers
// Command defer_cost times a mutex-protected increment three ways. Build it with
// -gcflags=-d=defer to see which defers the compiler open-coded.
package main

import (
	"fmt"
	"sync"
	"testing"
)

type counter struct {
	mu sync.Mutex
	n  int
}

//go:noinline
func (c *counter) incDirect() {
	c.mu.Lock()
	c.n++
	c.mu.Unlock()
}

//go:noinline
func (c *counter) incDeferred() {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.n++
}

// incInLoop defers inside a loop, which the compiler cannot open-code: each
// iteration pushes a defer record that runs when the function returns.
//
//go:noinline
func (c *counter) incInLoop(times int) {
	for range times {
		c.mu.Lock()
		defer c.mu.Unlock()
		c.n++
		break
	}
}

func main() {
	var c counter
	for _, bc := range []struct {
		name string
		f    func(b *testing.B)
	}{
		{"Unlock called directly", func(b *testing.B) {
			for range b.N {
				c.incDirect()
			}
		}},
		{"defer Unlock (open-coded)", func(b *testing.B) {
			for range b.N {
				c.incDeferred()
			}
		}},
		{"defer Unlock inside a loop", func(b *testing.B) {
			for range b.N {
				c.incInLoop(1)
			}
		}},
	} {
		r := testing.Benchmark(bc.f)
		fmt.Printf("%-28s %6.2f ns/op %d allocs/op\n", bc.name, float64(r.T.Nanoseconds())/float64(r.N), r.AllocsPerOp())
	}
}
