package main

import (
	"fmt"
	"sync"
)

// Counter counts events from many goroutines.
type Counter struct {
	mu sync.Mutex
	n  map[string]int
}

// Inc has a value receiver, so it locks a copy of the mutex: no protection.
func (c Counter) Inc(key string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.n[key]++
}

func main() {
	c := Counter{n: map[string]int{}}
	c.Inc("login")
	fmt.Println(c.n["login"])
}
