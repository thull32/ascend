package main

import "fmt"

func main() {
	x := [3]int{1, 2, 3} // an array: the three ints are the value
	y := x               // copies all three
	y[0] = 9
	fmt.Println(x, y, x == y)

	s := x[:] // a slice: a view of x's memory
	s[0] = 7
	fmt.Println(x, len(s), cap(s))
}
