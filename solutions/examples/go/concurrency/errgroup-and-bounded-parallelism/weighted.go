// Command weighted bounds work by the memory it holds rather than by a count
// of goroutines, with golang.org/x/sync/semaphore shared across calls.
package main

import (
	"context"
	"errors"
	"fmt"
	"time"

	"golang.org/x/sync/errgroup"
	"golang.org/x/sync/semaphore"
)

type File struct {
	Name string
	Size int64 // bytes the decoder will hold in memory
}

// budget bounds the memory every decode in the process may hold at once.
const budgetBytes = 512 << 20

var budget = semaphore.NewWeighted(budgetBytes)

func decode(ctx context.Context, f File) error {
	select {
	case <-time.After(time.Millisecond):
	case <-ctx.Done():
		return ctx.Err()
	}
	if f.Name == "corrupt.png" {
		return errors.New(f.Name + ": bad header")
	}
	return nil
}

func DecodeAll(ctx context.Context, files []File) error {
	g, ctx := errgroup.WithContext(ctx)
	for _, f := range files {
		weight := min(f.Size, budgetBytes) // a weight above the size would wait forever
		if err := budget.Acquire(ctx, weight); err != nil {
			g.Wait()
			return context.Cause(ctx) // the group's first error, or why the caller gave up
		}
		g.Go(func() error {
			defer budget.Release(weight)
			return decode(ctx, f)
		})
	}
	return g.Wait()
}

func main() {
	files := []File{{"a.png", 300 << 20}, {"b.png", 300 << 20}, {"corrupt.png", 1 << 20}, {"huge.tiff", 2 << 30}}
	fmt.Println(DecodeAll(context.Background(), files))
	fmt.Println(DecodeAll(context.Background(), files[:2]))
}
