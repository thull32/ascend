package main

import (
	"context"
	"errors"
	"fmt"
	"sync/atomic"

	"golang.org/x/sync/errgroup"
)

func main() {
	g, ctx := errgroup.WithContext(context.Background())
	g.SetLimit(1)
	var ran atomic.Int32
	for i := range 5 {
		g.Go(func() error {
			ran.Add(1)
			if i == 1 {
				return errors.New("boom")
			}
			return ctx.Err()
		})
	}
	fmt.Println(g.Wait(), ran.Load())
}
