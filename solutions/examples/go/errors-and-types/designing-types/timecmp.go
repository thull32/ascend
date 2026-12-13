package main

import (
	"fmt"
	"time"
)

func main() {
	t := time.Now()
	stored := t.Round(0) // what survives a round trip through a database: no monotonic reading
	fmt.Println(t == stored, t.Equal(stored))

	utc := t.UTC()
	fmt.Println(t == utc, t.Equal(utc))

	ten, twenty := 0.1, 0.2 // dollars as float64
	fmt.Println(ten+twenty, ten+twenty == 0.3)
	var a, b int64 = 10, 20 // cents as integers
	fmt.Println(a+b, a+b == 30)
}
