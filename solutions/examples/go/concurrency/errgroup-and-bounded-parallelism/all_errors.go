// Command all_errors runs every check and reports every failure: no
// WithContext (one failure must not cancel the rest), and each goroutine
// keeps its own error in its own slot.
package main

import (
	"context"
	"errors"
	"fmt"

	"golang.org/x/sync/errgroup"
)

type Check func(context.Context) error

// CheckAll runs every check, at most 8 at a time, and returns every failure.
func CheckAll(ctx context.Context, checks []Check) error {
	errs := make([]error, len(checks))
	var g errgroup.Group
	g.SetLimit(8)
	for i, check := range checks {
		g.Go(func() error {
			errs[i] = check(ctx)
			return nil // never fail the group: we want every result
		})
	}
	g.Wait()
	return errors.Join(errs...)
}

func main() {
	ok := func(context.Context) error { return nil }
	fail := func(msg string) Check {
		return func(context.Context) error { return errors.New(msg) }
	}
	fmt.Println(CheckAll(context.Background(), []Check{ok, fail("disk 91% full"), ok, fail("cert expires in 3 days")}))
}
