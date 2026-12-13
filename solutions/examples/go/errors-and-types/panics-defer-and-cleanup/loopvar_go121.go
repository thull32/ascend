//go:build go1.21

// Command loopvar_go121 is the same loop as loopvar.go, compiled with Go 1.21's
// loop-variable semantics (the build constraint sets this file's language version).
package main

import "fmt"

func closeAll(names []string) {
	for _, name := range names {
		defer func() { fmt.Println("closing", name) }()
	}
	fmt.Println("all opened")
}

func main() {
	closeAll([]string{"a.csv", "b.csv", "c.csv"})
}
