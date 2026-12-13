package main

import "fmt"

func main() {
	var a chan int // never made: nil
	b := make(chan int, 1)
	b <- 7
	select {
	case v := <-a:
		fmt.Println("a", v)
	case v := <-b:
		fmt.Println("b", v)
	}
}
