package main

import "fmt"

// Filter is what a report is grouped by.
type Filter struct {
	Region string
	Tags   []string
}

func main() {
	counts := map[Filter]int{}
	counts[Filter{Region: "eu"}]++
	fmt.Println(counts)
}
