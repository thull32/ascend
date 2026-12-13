package main

import (
	"fmt"
	"time"
)

type Clock interface {
	Now() time.Time
	Since(t time.Time) time.Duration
}

// fixedClock is a test fake that only needed Now.
type fixedClock struct {
	Clock
	t time.Time
}

func (f fixedClock) Now() time.Time { return f.t }

func main() {
	var c Clock = fixedClock{t: time.Unix(0, 0)}
	fmt.Println(c.Since(c.Now()))
}
