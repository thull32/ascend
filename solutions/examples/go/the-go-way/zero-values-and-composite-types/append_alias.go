package main

import "fmt"

// show prints a slice header: its length, capacity and the address of the
// backing array (%p on a slice prints the address of its first element).
func show(name string, s []int) {
	fmt.Printf("%-4s len=%d cap=%d array=%p %v\n", name, len(s), cap(s), s, s)
}

func main() {
	base := make([]int, 3, 4) // one spare slot
	copy(base, []int{1, 2, 3})
	a := append(base, 10)
	b := append(base, 20)
	show("base", base)
	show("a", a)
	show("b", b)

	full := []int{1, 2, 3} // no spare slot
	c := append(full, 10)
	d := append(full, 20)
	show("full", full)
	show("c", c)
	show("d", d)
}
