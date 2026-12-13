package main

import (
	"fmt"
	"time"
)

func produce(out chan int) {
	for i := 0; ; i++ {
		out <- i
	}
}

func main() {
	ch := make(chan int)
	go produce(ch)
	fmt.Println(<-ch, <-ch)
	close(ch)
	time.Sleep(100 * time.Millisecond)
	fmt.Println("done")
}
