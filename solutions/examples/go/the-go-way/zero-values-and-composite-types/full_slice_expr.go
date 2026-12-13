package main

import (
	"fmt"
	"slices"
)

// leaky returns the first two elements, and the rest of xs's capacity with them.
func leaky(xs []int) []int { return xs[:2] }

// capped returns the first two elements with capacity 2: an append must copy.
func capped(xs []int) []int { return xs[:2:2] }

func main() {
	xs := []int{1, 2, 3, 4}
	h := append(leaky(xs), 99)
	fmt.Println(xs, h, cap(leaky(xs)))

	ys := []int{1, 2, 3, 4}
	k := append(capped(ys), 99)
	fmt.Println(ys, k, cap(capped(ys)))

	base := []int{1, 2, 3}
	mine := append(slices.Clone(base), 4) // Clone: a new array nobody else holds
	fmt.Println(base, mine)
}
