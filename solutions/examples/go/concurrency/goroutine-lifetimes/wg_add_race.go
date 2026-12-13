package main

import (
	"fmt"
	"sync"
	"sync/atomic"
)

func resizeAll(images []string) int64 {
	var done atomic.Int64
	var wg sync.WaitGroup
	for range images {
		go func() {
			wg.Add(1) // too late: Wait may already have seen zero
			defer wg.Done()
			done.Add(1)
		}()
	}
	wg.Wait()
	return done.Load()
}

func main() {
	images := make([]string, 100)
	for range 5 {
		fmt.Print(resizeAll(images), " ")
	}
	fmt.Println()
}
