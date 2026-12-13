package main

import (
	"fmt"
	"maps"
	"slices"
)

func main() {
	seats := map[string]int{"ana": 1, "bo": 2, "cy": 3, "dee": 4, "eve": 5, "fay": 6}
	for range 3 {
		for user := range seats {
			fmt.Print(user, " ")
		}
		fmt.Println()
	}
	for _, user := range slices.Sorted(maps.Keys(seats)) { // when order matters
		fmt.Print(user, " ")
	}
	fmt.Println()
}
