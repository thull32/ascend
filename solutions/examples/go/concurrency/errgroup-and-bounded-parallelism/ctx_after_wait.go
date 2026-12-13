// Command ctx_after_wait shows the context errgroup.WithContext returns being
// used after Wait: Wait cancels it even when every goroutine succeeded.
package main

import (
	"context"
	"fmt"

	"golang.org/x/sync/errgroup"
)

type Page struct {
	Profile, Orders, Recommendations string
}

func call(ctx context.Context, what string) (string, error) {
	if err := ctx.Err(); err != nil {
		return "", fmt.Errorf("%s: %w", what, err)
	}
	return what + " ok", nil
}

func LoadPage(ctx context.Context, userID string) (Page, error) {
	var p Page
	g, ctx := errgroup.WithContext(ctx) // shadows the caller's ctx
	g.Go(func() (err error) {
		p.Profile, err = call(ctx, "profile")
		return err
	})
	g.Go(func() (err error) {
		p.Orders, err = call(ctx, "orders")
		return err
	})
	if err := g.Wait(); err != nil {
		return Page{}, err
	}
	var err error
	p.Recommendations, err = call(ctx, "recommendations") // ctx is cancelled now
	return p, err
}

func main() {
	p, err := LoadPage(context.Background(), "u1")
	fmt.Printf("%+v\n%v\n", p, err)
}
