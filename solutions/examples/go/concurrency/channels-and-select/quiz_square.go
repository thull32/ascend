package main

import "fmt"

func square(in <-chan int) <-chan int {
	out := make(chan int, 100)
	go func() {
		for n := range in {
			out <- n * n
		}
	}()
	return out
}

func main() {
	in := make(chan int)
	go func() {
		defer close(in)
		for i := range 3 {
			in <- i
		}
	}()
	out := square(in)
	fmt.Println(<-out, <-out, <-out)
}
