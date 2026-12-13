// aux: measures producing values as a slice, an iter.Seq, iter.Pull and a channel; the lesson shows its numbers
// Command iter_cost sums the squares of 0..n-1 produced four ways: returned as a
// slice, pushed by an iter.Seq, pulled through iter.Pull, and sent on an
// unbuffered channel by a goroutine. It prints ns per value and bytes allocated
// per run. Run it with GOMAXPROCS=1 and with the default.
package main

import (
	"fmt"
	"iter"
	"testing"
)

const n = 100_000

func squaresSlice(n int) []int {
	out := make([]int, 0, n)
	for i := range n {
		out = append(out, i*i)
	}
	return out
}

func squaresSeq(n int) iter.Seq[int] {
	return func(yield func(int) bool) {
		for i := range n {
			if !yield(i * i) {
				return
			}
		}
	}
}

func squaresChan(n int) <-chan int {
	ch := make(chan int)
	go func() {
		defer close(ch)
		for i := range n {
			ch <- i * i
		}
	}()
	return ch
}

var sink int

func report(name string, f func(b *testing.B)) {
	r := testing.Benchmark(f)
	fmt.Printf("%-22s %7.2f ns/value %9d B/run\n", name, float64(r.NsPerOp())/n, r.AllocedBytesPerOp())
}

func main() {
	report("slice", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			s := 0
			for _, v := range squaresSlice(n) {
				s += v
			}
			sink = s
		}
	})
	report("iter.Seq", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			s := 0
			for v := range squaresSeq(n) {
				s += v
			}
			sink = s
		}
	})
	report("iter.Pull", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			next, stop := iter.Pull(squaresSeq(n))
			s := 0
			for {
				v, ok := next()
				if !ok {
					break
				}
				s += v
			}
			stop()
			sink = s
		}
	})
	report("channel + goroutine", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			s := 0
			for v := range squaresChan(n) {
				s += v
			}
			sink = s
		}
	})
}
