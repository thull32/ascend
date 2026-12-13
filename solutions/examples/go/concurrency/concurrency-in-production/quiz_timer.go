package main

import (
	"fmt"
	"time"
)

func main() {
	t := time.NewTimer(10 * time.Millisecond)
	time.Sleep(20 * time.Millisecond) // the timer has fired; nobody received
	t.Reset(time.Hour)
	select {
	case <-t.C:
		fmt.Println("fired")
	case <-time.After(50 * time.Millisecond):
		fmt.Println("nothing yet")
	}
}
