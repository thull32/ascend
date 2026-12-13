package main

import "fmt"

func f() (n int) {
	defer func() { n++ }()
	n = 1
	defer fmt.Println("deferred:", n)
	return n * 10
}

func main() {
	fmt.Println(f())
}
