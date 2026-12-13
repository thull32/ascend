// aux: no stale tick after Timer.Reset on Go 1.27, even in a module that declares go 1.22
package main

import (
	"fmt"
	"time"
)

func main() {
	t := time.NewTimer(time.Millisecond)
	time.Sleep(10 * time.Millisecond) // the timer has fired; nobody received
	t.Reset(time.Hour)
	select {
	case <-t.C:
		fmt.Println("stale tick received after Reset")
	case <-time.After(50 * time.Millisecond):
		fmt.Println("no stale tick")
	}
}
