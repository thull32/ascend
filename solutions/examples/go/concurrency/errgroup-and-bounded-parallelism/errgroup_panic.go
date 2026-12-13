// Command errgroup_panic shows what a panic in a function passed to
// errgroup's Go does with golang.org/x/sync v0.25.0: the process ends, and
// recover in the caller of Wait never sees it.
package main

import (
	"fmt"

	"golang.org/x/sync/errgroup"
)

func process(items []string) (err error) {
	defer func() {
		if r := recover(); r != nil { // never runs: the panic is on another goroutine
			err = fmt.Errorf("recovered: %v", r)
		}
	}()
	var g errgroup.Group
	for _, it := range items {
		g.Go(func() error {
			var m map[string]int
			m[it]++ // a nil map: panics
			return nil
		})
	}
	return g.Wait()
}

func main() {
	fmt.Println(process([]string{"a"}))
}
