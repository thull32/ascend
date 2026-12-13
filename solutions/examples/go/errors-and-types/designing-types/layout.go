package main

import (
	"fmt"
	"unsafe"
)

// Event in the order its fields were thought of.
type Event struct {
	Deleted  bool
	ID       int64
	Archived bool
	Score    float64
	Pinned   bool
	Count    int32
}

// PackedEvent has the same fields, largest alignment first.
type PackedEvent struct {
	ID       int64
	Score    float64
	Count    int32
	Deleted  bool
	Archived bool
	Pinned   bool
}

func main() {
	fmt.Println(unsafe.Sizeof(Event{}), unsafe.Sizeof(PackedEvent{}))
	fmt.Println(unsafe.Offsetof(Event{}.ID), unsafe.Offsetof(Event{}.Score), unsafe.Offsetof(Event{}.Count))
	const n = 1_000_000
	fmt.Printf("%d MB vs %d MB for a million\n", n*unsafe.Sizeof(Event{})/1e6, n*unsafe.Sizeof(PackedEvent{})/1e6)
}
