package exercise

import (
	"context"

	"golang.org/x/sync/errgroup"
)

// Prices looks up the price of every SKU, at most limit lookups at a time,
// and returns the prices in the order of skus, or the first error.
func Prices(ctx context.Context, skus []string, limit int, lookup func(context.Context, string) (int, error)) ([]int, error) {
	// The first lookup to fail cancels ctx, so the others give up early.
	g, ctx := errgroup.WithContext(ctx)
	// Go blocks while limit lookups are running: at most limit goroutines.
	g.SetLimit(limit)
	// Each goroutine writes only its own element: no mutex, and the order
	// of skus is kept.
	prices := make([]int, len(skus))
	for i, sku := range skus {
		g.Go(func() error {
			p, err := lookup(ctx, sku)
			if err != nil {
				return err
			}
			prices[i] = p
			return nil
		})
	}
	// Wait returns the first error; the others are discarded.
	if err := g.Wait(); err != nil {
		return nil, err
	}
	return prices, nil
}
