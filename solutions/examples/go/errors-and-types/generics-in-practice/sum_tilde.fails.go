package main

import "fmt"

type Number interface {
	int | int64 | float64
}

func Sum[T Number](xs []T) T {
	var total T
	for _, x := range xs {
		total += x
	}
	return total
}

type Cents int64

func main() {
	fmt.Println(Sum([]Cents{1999, 500}))
}
