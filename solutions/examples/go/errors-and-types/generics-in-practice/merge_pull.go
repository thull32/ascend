package main

import (
	"fmt"
	"iter"
	"slices"
)

// Merge yields the values of two sorted sequences in sorted order. A range
// loop can drive only one push iterator, so Merge turns both into pull
// iterators and decides which one to advance.
func Merge(a, b iter.Seq[int]) iter.Seq[int] {
	return func(yield func(int) bool) {
		nextA, stopA := iter.Pull(a)
		defer stopA()
		nextB, stopB := iter.Pull(b)
		defer stopB()

		va, okA := nextA()
		vb, okB := nextB()
		for okA || okB {
			if okA && (!okB || va <= vb) {
				if !yield(va) {
					return
				}
				va, okA = nextA()
			} else {
				if !yield(vb) {
					return
				}
				vb, okB = nextB()
			}
		}
	}
}

func main() {
	shard1 := slices.Values([]int{1, 4, 9})
	shard2 := slices.Values([]int{2, 3, 10, 11})
	fmt.Println(slices.Collect(Merge(shard1, shard2)))
}
