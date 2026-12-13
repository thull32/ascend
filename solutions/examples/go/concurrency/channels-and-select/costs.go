// aux: the cost table: a function call, a mutex-protected slice, channel handoffs, generators and timers
package main

import (
	"fmt"
	"iter"
	"sync"
	"testing"
	"time"
)

var sink int

//go:noinline
func consume(v int) int { return v * 2 }

func handoff(b *testing.B, capacity int) {
	ch := make(chan int, capacity)
	done := make(chan int)
	go func() {
		s := 0
		for v := range ch {
			s += consume(v)
		}
		done <- s
	}()
	for i := range b.N {
		ch <- i
	}
	close(ch)
	sink = <-done
}

func chanGen(done <-chan struct{}, n int) <-chan int {
	out := make(chan int)
	go func() {
		defer close(out)
		for i := range n {
			select {
			case out <- i:
			case <-done:
				return
			}
		}
	}()
	return out
}

func seqGen(n int) iter.Seq[int] {
	return func(yield func(int) bool) {
		for i := range n {
			if !yield(i) {
				return
			}
		}
	}
}

var benchmarks = []struct {
	name string
	f    func(b *testing.B)
}{
	{"function call", func(b *testing.B) {
		s := 0
		for i := range b.N {
			s += consume(i)
		}
		sink = s
	}},
	{"mutex-protected slice, push and pop", func(b *testing.B) {
		var mu sync.Mutex
		var q []int
		s := 0
		for i := range b.N {
			mu.Lock()
			q = append(q, i)
			mu.Unlock()
			mu.Lock()
			v := q[0]
			q = q[1:]
			mu.Unlock()
			s += consume(v)
		}
		sink = s
	}},
	{"unbuffered channel, one goroutine to another", func(b *testing.B) { handoff(b, 0) }},
	{"buffered channel, capacity 1", func(b *testing.B) { handoff(b, 1) }},
	{"buffered channel, capacity 128", func(b *testing.B) { handoff(b, 128) }},
	{"unbuffered request and reply", func(b *testing.B) {
		req, rep := make(chan int), make(chan int)
		go func() {
			for v := range req {
				rep <- consume(v)
			}
		}()
		s := 0
		for i := range b.N {
			req <- i
			s += <-rep
		}
		close(req)
		sink = s
	}},
	{"generator: goroutine and channel", func(b *testing.B) {
		done := make(chan struct{})
		defer close(done)
		s := 0
		for v := range chanGen(done, b.N) {
			s += consume(v)
		}
		sink = s
	}},
	{"generator: iter.Seq", func(b *testing.B) {
		s := 0
		for v := range seqGen(b.N) {
			s += consume(v)
		}
		sink = s
	}},
	{"generator: iter.Pull", func(b *testing.B) {
		next, stop := iter.Pull(seqGen(b.N))
		defer stop()
		s := 0
		for {
			v, ok := next()
			if !ok {
				break
			}
			s += consume(v)
		}
		sink = s
	}},
	{"select with time.After per iteration", func(b *testing.B) {
		in := make(chan int, 1)
		s := 0
		for i := range b.N {
			in <- i
			select {
			case v := <-in:
				s += v
			case <-time.After(time.Minute):
			}
		}
		sink = s
	}},
	{"select with one timer, Reset per iteration", func(b *testing.B) {
		in := make(chan int, 1)
		t := time.NewTimer(time.Minute)
		defer t.Stop()
		s := 0
		for i := range b.N {
			in <- i
			t.Reset(time.Minute)
			select {
			case v := <-in:
				s += v
			case <-t.C:
			}
		}
		sink = s
	}},
}

func main() {
	for _, bm := range benchmarks {
		r := testing.Benchmark(bm.f)
		fmt.Printf("%-46s %8.1f ns/op %4d B/op %2d allocs/op\n", bm.name, float64(r.T.Nanoseconds())/float64(r.N), r.AllocedBytesPerOp(), r.AllocsPerOp())
	}
}
