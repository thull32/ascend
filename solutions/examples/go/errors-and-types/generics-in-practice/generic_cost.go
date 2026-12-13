// aux: measures a generic function against its concrete and interface-based versions; the lesson shows its numbers
// Command generic_cost compares one computation written three ways: for a concrete
// type, over an interface, and with a type parameter instantiated with a value type
// and with a pointer type. Run it a few times; it prints ns per element.
package main

import (
	"fmt"
	"slices"
	"testing"
)

type Pricer interface{ Price() int }

type Item struct{ cents, qty int }

func (it Item) Price() int { return it.cents * it.qty }

type PItem struct{ cents, qty int }

func (it *PItem) Price() int { return it.cents * it.qty }

//go:noinline
func totalItems(xs []Item) int {
	t := 0
	for _, x := range xs {
		t += x.Price()
	}
	return t
}

//go:noinline
func totalPricers(xs []Pricer) int {
	t := 0
	for _, x := range xs {
		t += x.Price()
	}
	return t
}

//go:noinline
func total[T Pricer](xs []T) int {
	t := 0
	for _, x := range xs {
		t += x.Price()
	}
	return t
}

//go:noinline
func containsInt(xs []int, v int) bool {
	for _, x := range xs {
		if x == v {
			return true
		}
	}
	return false
}

//go:noinline
func containsAny(xs []any, v any) bool {
	for _, x := range xs {
		if x == v {
			return true
		}
	}
	return false
}

const n = 10_000

func perElem(f func(b *testing.B)) float64 {
	r := testing.Benchmark(f)
	return float64(r.T.Nanoseconds()) / float64(r.N) / n
}

var sink int
var sinkB bool

func main() {
	items := make([]Item, n)
	pricers := make([]Pricer, n)
	pitems := make([]*PItem, n)
	ints := make([]int, n)
	anys := make([]any, n)
	for i := range n {
		items[i] = Item{i, 2}
		pricers[i] = items[i]
		pitems[i] = &PItem{i, 2}
		ints[i] = i
		anys[i] = i
	}
	fmt.Printf("%-40s %6.2f ns/elem\n", "concrete totalItems([]Item)", perElem(func(b *testing.B) {
		for b.Loop() {
			sink = totalItems(items)
		}
	}))
	fmt.Printf("%-40s %6.2f ns/elem\n", "generic total[Item]", perElem(func(b *testing.B) {
		for b.Loop() {
			sink = total(items)
		}
	}))
	fmt.Printf("%-40s %6.2f ns/elem\n", "generic total[*PItem]", perElem(func(b *testing.B) {
		for b.Loop() {
			sink = total(pitems)
		}
	}))
	fmt.Printf("%-40s %6.2f ns/elem\n", "interface totalPricers([]Pricer)", perElem(func(b *testing.B) {
		for b.Loop() {
			sink = totalPricers(pricers)
		}
	}))
	fmt.Printf("%-40s %6.2f ns/elem\n", "concrete containsInt (miss)", perElem(func(b *testing.B) {
		for b.Loop() {
			sinkB = containsInt(ints, -1)
		}
	}))
	fmt.Printf("%-40s %6.2f ns/elem\n", "generic slices.Contains[int] (miss)", perElem(func(b *testing.B) {
		for b.Loop() {
			sinkB = slices.Contains(ints, -1)
		}
	}))
	fmt.Printf("%-40s %6.2f ns/elem\n", "interface containsAny([]any) (miss)", perElem(func(b *testing.B) {
		for b.Loop() {
			sinkB = containsAny(anys, -1)
		}
	}))
}
