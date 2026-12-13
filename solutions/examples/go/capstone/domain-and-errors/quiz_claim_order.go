package main

import (
	"fmt"
	"math"
	"slices"
)

type Job struct {
	ID       string
	Priority int
}

// byPriority orders jobs highest priority first.
func byPriority(a, b Job) int {
	return b.Priority - a.Priority
}

func main() {
	jobs := []Job{{"low", math.MinInt}, {"high", 1}, {"mid", 0}}
	slices.SortFunc(jobs, byPriority)
	fmt.Println(jobs)
}
