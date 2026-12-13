// aux: measures a method call made directly, through an interface and through a generic function; the lesson shows its numbers
// Command call_cost calls a small method 1,000 times per operation: on the
// concrete type, through an interface, and through a type parameter, once
// with the method inlinable and once with inlining forbidden.
package main

import (
	"fmt"
	"testing"
)

type Counter struct{ n int }

func (c *Counter) Add(d int) { c.n += d }

type Slow struct{ n int }

//go:noinline
func (s *Slow) Add(d int) { s.n += d }

type Adder interface{ Add(int) }

//go:noinline
func direct(c *Counter, n int) {
	for i := range n {
		c.Add(i)
	}
}

//go:noinline
func directSlow(s *Slow, n int) {
	for i := range n {
		s.Add(i)
	}
}

//go:noinline
func viaInterface(a Adder, n int) {
	for i := range n {
		a.Add(i)
	}
}

//go:noinline
func viaGeneric[T Adder](a T, n int) {
	for i := range n {
		a.Add(i)
	}
}

func bench(name string, f func()) {
	r := testing.Benchmark(func(b *testing.B) {
		for b.Loop() {
			f()
		}
	})
	fmt.Printf("%-34s %5.2f ns/call\n", name, float64(r.NsPerOp())/1000)
}

func main() {
	const n = 1000
	c, s := &Counter{}, &Slow{}
	bench("direct, inlined", func() { direct(c, n) })
	bench("direct, not inlined", func() { directSlow(s, n) })
	bench("interface (Counter)", func() { viaInterface(c, n) })
	bench("interface (Slow)", func() { viaInterface(s, n) })
	bench("generic, T = *Counter", func() { viaGeneric(c, n) })
	bench("generic, T = *Slow", func() { viaGeneric(s, n) })
}
