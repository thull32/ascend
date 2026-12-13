package main

import "fmt"

// Number is satisfied by any type whose underlying type is one of these.
type Number interface {
	~int | ~int64 | ~float64
}

// Sum adds up xs. S is the caller's slice type, so a named slice type works too.
func Sum[S ~[]E, E Number](xs S) E {
	var total E
	for _, x := range xs {
		total += x
	}
	return total
}

type Cents int64

type Basket []Cents

func main() {
	fmt.Println(Sum(Basket{1999, 500}))       // S = Basket, E = Cents
	fmt.Println(Sum([]float64{0.25, 0.5}))    // S = []float64, E = float64
	fmt.Println(Sum[[]int]([]int{1, 2, 3}))   // S given, E inferred from it
	fmt.Println(Sum[[]int64, int64](nil) + 7) // both given
}
