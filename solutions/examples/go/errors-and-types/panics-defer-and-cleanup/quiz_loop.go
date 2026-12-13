package main

import "fmt"

func main() {
	for i := range 3 {
		defer func() { fmt.Print(i) }()
	}
	fmt.Print("go ")
}
