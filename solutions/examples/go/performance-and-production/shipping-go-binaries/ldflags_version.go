// Command ldflags_version prints a version that the linker sets.
package main

import "fmt"

// version is replaced at link time:
//
//	go build -ldflags "-X main.version=v0.3.1"
//
// The variable must be a package-level string, and the name must be the
// package's import path ("main" for a command) followed by the variable's.
var version = "dev"

func main() {
	fmt.Println("version:", version)
}
