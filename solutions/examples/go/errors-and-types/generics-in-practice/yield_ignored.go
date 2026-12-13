package main

import "fmt"

// retries yields attempt numbers 1, 2, 3 and ignores what yield returns.
func retries(yield func(int) bool) {
	for attempt := 1; attempt <= 3; attempt++ {
		yield(attempt)
	}
}

func main() {
	for attempt := range retries {
		fmt.Println("attempt", attempt)
		if attempt == 1 {
			break // the first attempt succeeded
		}
	}
}
