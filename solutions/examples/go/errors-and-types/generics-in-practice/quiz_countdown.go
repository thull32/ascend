package main

import "fmt"

func countdown(yield func(int) bool) {
	for i := 3; i > 0; i-- {
		fmt.Println("yielding", i)
		if !yield(i) {
			fmt.Println("stopped")
			return
		}
	}
	fmt.Println("done")
}

func main() {
	for n := range countdown {
		if n == 2 {
			break
		}
		fmt.Println("got", n)
	}
}
