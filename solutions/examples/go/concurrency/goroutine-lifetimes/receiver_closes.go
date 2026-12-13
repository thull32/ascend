package main

import "fmt"

// numbers sends 0, 1, 2, ... on out until ... nobody said.
func numbers(out chan int) {
	for i := 0; ; i++ {
		out <- i
	}
}

func main() {
	ch := make(chan int)
	go numbers(ch)
	for v := range ch {
		if v == 3 {
			close(ch) // the receiver "stops" the producer
			break
		}
		fmt.Println(v)
	}
	select {} // keep main alive, as a server would be
}
