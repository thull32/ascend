// aux: benchmarks building a 10,000-element slice with and without preallocation; the lesson shows its numbers
// Command prealloc compares three ways to collect n IDs: append to a nil
// slice, append into make([]T, 0, n), and assign into make([]T, n).
package main

import (
	"fmt"
	"testing"
)

type ID struct{ Hi, Lo uint64 }

var sink []ID

func grow(n int) []ID {
	var ids []ID
	for i := range n {
		ids = append(ids, ID{Lo: uint64(i)})
	}
	return ids
}

func prealloc(n int) []ID {
	ids := make([]ID, 0, n)
	for i := range n {
		ids = append(ids, ID{Lo: uint64(i)})
	}
	return ids
}

func indexed(n int) []ID {
	ids := make([]ID, n)
	for i := range ids {
		ids[i] = ID{Lo: uint64(i)}
	}
	return ids
}

func main() {
	const n = 10000
	for _, c := range []struct {
		name string
		f    func(int) []ID
	}{{"append to nil", grow}, {"make(0, n) + append", prealloc}, {"make(n) + index", indexed}} {
		r := testing.Benchmark(func(b *testing.B) {
			b.ReportAllocs()
			for b.Loop() {
				sink = c.f(n)
			}
		})
		fmt.Printf("%-20s %7.1f µs/op %8d B/op %3d allocs/op\n", c.name, float64(r.NsPerOp())/1000, r.AllocedBytesPerOp(), r.AllocsPerOp())
	}
}
