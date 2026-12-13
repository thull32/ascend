// aux: measures sort.Slice against slices.SortFunc and slices.Sort; the lesson shows its numbers
// Command sort_cost sorts 100,000 orders by total with sort.Slice and with
// slices.SortFunc, and 100,000 ints with sort.Ints and slices.Sort, on fresh copies
// of the same shuffled input, and prints milliseconds per sort and allocations.
package main

import (
	"cmp"
	"fmt"
	"math/rand/v2"
	"slices"
	"sort"
	"testing"
)

type Order struct {
	ID       int64
	Customer string
	Total    int
}

const n = 100_000

func report(name string, f func(b *testing.B)) {
	r := testing.Benchmark(f)
	fmt.Printf("%-34s %6.2f ms/sort %3d allocs/sort\n", name, float64(r.NsPerOp())/1e6, r.AllocsPerOp())
}

func main() {
	rng := rand.New(rand.NewPCG(1, 2))
	orders := make([]Order, n)
	ints := make([]int, n)
	for i := range orders {
		orders[i] = Order{ID: int64(i), Customer: "c", Total: rng.IntN(1_000_000)}
		ints[i] = orders[i].Total
	}
	work := make([]Order, n)
	worki := make([]int, n)
	report("sort.Slice (orders by total)", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			copy(work, orders)
			sort.Slice(work, func(i, j int) bool { return work[i].Total < work[j].Total })
		}
	})
	report("slices.SortFunc (orders by total)", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			copy(work, orders)
			slices.SortFunc(work, func(a, b Order) int { return cmp.Compare(a.Total, b.Total) })
		}
	})
	report("sort.Ints", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			copy(worki, ints)
			sort.Ints(worki)
		}
	})
	report("slices.Sort", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			copy(worki, ints)
			slices.Sort(worki)
		}
	})
}
