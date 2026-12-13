// Command semantics shows when a deferred call's arguments are evaluated, the
// order deferred calls run in, and a deferred closure assigning a named result.
package main

import "fmt"

func status() (code int) {
	defer func() { code *= 10 }() // runs after `return` has set code
	code = 4
	return code + 1
}

func main() {
	n := 1
	defer fmt.Println("deferred Println, argument evaluated at the defer: n =", n)
	defer func() { fmt.Println("deferred closure, reads n when it runs: n =", n) }()
	n = 3
	fmt.Println("status() =", status())
}
