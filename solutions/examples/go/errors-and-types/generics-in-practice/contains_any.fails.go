package main

import "fmt"

// Contains reports whether v is in xs.
func Contains[T any](xs []T, v T) bool {
	for _, x := range xs {
		if x == v {
			return true
		}
	}
	return false
}

func main() {
	fmt.Println(Contains([]string{"eu", "us"}, "us"))
}
