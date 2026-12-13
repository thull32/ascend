// Command loopvar shows that since Go 1.22 each iteration has its own loop variable,
// so each deferred closure sees its own name; the defers still wait for the function to return.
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
