package main

import (
	"context"
	"errors"
	"fmt"

	"golang.org/x/sync/errgroup"
)

func main() {
	g, ctx := errgroup.WithContext(context.Background())
	g.Go(func() error {
		<-ctx.Done()
		fmt.Println("server: shutting down")
		return nil
	})
	g.Go(func() error {
		return errors.New("expiry: database unreachable")
	})
	fmt.Println("run returned:", g.Wait())
}
