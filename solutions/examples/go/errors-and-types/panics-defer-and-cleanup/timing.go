// aux: produces the early-evaluation timing transcript the lesson shows
// Command timing shows the classic early-evaluation surprise: time.Since in a
// deferred call's argument is computed at the defer statement.
package main

import (
	"log"
	"os"
	"time"
)

func handleWrong() {
	start := time.Now()
	defer log.Printf("handleWrong took %v", time.Since(start)) // evaluated now
	time.Sleep(50 * time.Millisecond)
}

func handleRight() {
	start := time.Now()
	defer func() { log.Printf("handleRight took %v", time.Since(start)) }()
	time.Sleep(50 * time.Millisecond)
}

func main() {
	log.SetFlags(0)
	log.SetOutput(os.Stdout)
	handleWrong()
	handleRight()
}
