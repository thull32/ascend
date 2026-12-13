// aux: measures returning an error against a panic/recover round trip; the lesson shows its numbers
// Command cost times the failure path six ways: return a sentinel error,
// return a wrapped error, return an error that records its stack (as
// github.com/pkg/errors does), return an error 20 frames up, and a panic
// recovered one frame and 20 frames up. Run it a few times; it prints ns and
// allocations per operation.
package main

import (
	"errors"
	"fmt"
	"runtime"
	"testing"
)

var errBad = errors.New("bad input")

//go:noinline
func fail(n int) (int, error) {
	if n >= 0 {
		return 0, errBad
	}
	return n, nil
}

//go:noinline
func failWrapped(n int) (int, error) {
	if _, err := fail(n); err != nil {
		return 0, fmt.Errorf("parse field %d: %w", n, err)
	}
	return n, nil
}

// stackError records the call stack where it was created.
type stackError struct {
	err error
	pcs []uintptr
}

func (e *stackError) Error() string { return e.err.Error() }
func (e *stackError) Unwrap() error { return e.err }

//go:noinline
func failWithStack(n int) (int, error) {
	if _, err := fail(n); err != nil {
		pcs := make([]uintptr, 32)
		return 0, &stackError{err: err, pcs: pcs[:runtime.Callers(2, pcs)]}
	}
	return n, nil
}

//go:noinline
func failDeep(depth, n int) (int, error) {
	if depth == 0 {
		return fail(n)
	}
	v, err := failDeep(depth-1, n)
	if err != nil {
		return 0, err
	}
	return v, nil
}

//go:noinline
func panicDeep(depth, n int) int {
	if depth == 0 {
		if n >= 0 {
			panic(errBad)
		}
		return n
	}
	return panicDeep(depth-1, n)
}

//go:noinline
func recovered(depth, n int) (v int, err error) {
	defer func() {
		if r := recover(); r != nil {
			err = r.(error)
		}
	}()
	return panicDeep(depth, n), nil
}

var sink error

func main() {
	cases := []struct {
		name string
		f    func(b *testing.B)
	}{
		{"return sentinel error", func(b *testing.B) {
			for i := range b.N {
				_, sink = fail(i)
			}
		}},
		{"return fmt.Errorf %w", func(b *testing.B) {
			for i := range b.N {
				_, sink = failWrapped(i)
			}
		}},
		{"return error with its stack", func(b *testing.B) {
			for i := range b.N {
				_, sink = failWithStack(i)
			}
		}},
		{"return error 20 frames up", func(b *testing.B) {
			for i := range b.N {
				_, sink = failDeep(20, i)
			}
		}},
		{"panic, recover 1 frame up", func(b *testing.B) {
			for i := range b.N {
				_, sink = recovered(0, i)
			}
		}},
		{"panic, recover 20 frames up", func(b *testing.B) {
			for i := range b.N {
				_, sink = recovered(20, i)
			}
		}},
	}
	for _, c := range cases {
		r := testing.Benchmark(c.f)
		fmt.Printf("%-28s %8.1f ns/op %3d allocs/op\n", c.name, float64(r.T.Nanoseconds())/float64(r.N), r.AllocsPerOp())
	}
}
