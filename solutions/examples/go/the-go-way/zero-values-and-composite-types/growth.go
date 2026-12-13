// aux: prints the capacities append chooses on Go 1.27, on the heap and on the stack; the lesson shows its numbers
// Command growth appends one element at a time to a nil slice and prints
// every capacity append moves to, with the factor over the previous one.
// The heap runs store the slice in a global so that it escapes; the stack
// run keeps it local, where the compiler may start it in a stack buffer.
package main

import "fmt"

var sink any

func report(name string, caps []int) {
	fmt.Printf("%s:", name)
	for i, c := range caps {
		if i == 0 {
			fmt.Printf(" %d", c)
		} else {
			fmt.Printf(" %d (x%.2f)", c, float64(c)/float64(caps[i-1]))
		}
	}
	fmt.Println()
}

func heap[T any](n int) []int {
	var s []T
	var caps []int
	for range n {
		s = append(s, *new(T))
		sink = s
		if len(caps) == 0 || cap(s) != caps[len(caps)-1] {
			caps = append(caps, cap(s))
		}
	}
	return caps
}

func stack(n int) []int {
	var s []int
	var caps []int
	for range n {
		s = append(s, 0)
		if len(caps) == 0 || cap(s) != caps[len(caps)-1] {
			caps = append(caps, cap(s))
		}
	}
	return caps
}

func main() {
	report("[]int, heap", heap[int](20000))
	report("[]byte, heap", heap[byte](5000))
	report("[]int, stack", stack(20))
}
