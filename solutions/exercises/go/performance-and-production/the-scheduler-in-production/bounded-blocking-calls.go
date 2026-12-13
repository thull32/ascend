package exercise

import (
	"errors"
	"sync"
)

// MaxBlocking is how many calls to convert may run at once. Each call blocks
// in a system call, so each one holds an operating-system thread until it
// returns.
const MaxBlocking = 8

// ConvertAll calls convert once for every path, at most MaxBlocking at a
// time, and returns the errors joined in path order (nil if every call
// succeeded).
func ConvertAll(paths []string, convert func(path string) error) error {
	errs := make([]error, len(paths))
	sem := make(chan struct{}, MaxBlocking) // a slot per thread we are willing to block
	var wg sync.WaitGroup
	for i, p := range paths {
		sem <- struct{}{} // wait for a slot before starting the next call
		wg.Go(func() {
			defer func() { <-sem }()
			errs[i] = convert(p)
		})
	}
	wg.Wait()
	return errors.Join(errs...)
}
