// Command lostcancel holds the two shapes go vet's lostcancel check reports:
// a discarded CancelFunc, and one that a return path skips.
package main

import (
	"context"
	"errors"
	"time"
)

func lookup(ctx context.Context, key string) (string, error) { return key, ctx.Err() }

func fetchDiscarded(ctx context.Context, key string) (string, error) {
	ctx, _ = context.WithTimeout(ctx, time.Second)
	return lookup(ctx, key)
}

func fetchSkipped(ctx context.Context, key string) (string, error) {
	ctx, cancel := context.WithTimeout(ctx, time.Second)
	if key == "" {
		return "", errors.New("empty key") // returns without calling cancel
	}
	v, err := lookup(ctx, key)
	cancel()
	return v, err
}

func main() {
	fetchDiscarded(context.Background(), "a")
	fetchSkipped(context.Background(), "b")
}
