// aux: a request's deadline followed down a call chain with retries (the budget transcript)
// Command budget follows one request's deadline down a call chain: each
// layer asks for a timeout of its own, and gets whichever is earlier.
package main

import (
	"context"
	"fmt"
	"time"
)

// left reports how much of ctx's deadline remains, to the nearest 10ms.
func left(ctx context.Context) time.Duration {
	d, ok := ctx.Deadline()
	if !ok {
		return -1
	}
	return time.Until(d).Round(10 * time.Millisecond)
}

// slowBackend never answers; it returns when its context is done.
func slowBackend(ctx context.Context) error {
	<-ctx.Done()
	return ctx.Err()
}

func search(ctx context.Context) error {
	ctx, cancel := context.WithTimeout(ctx, 2*time.Second) // asks for 2s
	defer cancel()
	fmt.Println("search asked for 2s, has", left(ctx))
	for attempt := 1; attempt <= 3; attempt++ {
		actx, cancel := context.WithTimeout(ctx, 400*time.Millisecond) // per attempt
		fmt.Printf("  attempt %d asked for 400ms, has %v\n", attempt, left(actx))
		err := slowBackend(actx)
		cancel()
		if ctx.Err() != nil { // the whole budget is spent: stop retrying
			return fmt.Errorf("search, attempt %d: %w", attempt, ctx.Err())
		}
		fmt.Printf("  attempt %d: %v\n", attempt, err)
	}
	return nil
}

func main() {
	ctx, cancel := context.WithTimeout(context.Background(), time.Second) // the request's budget
	defer cancel()
	fmt.Println("handler has", left(ctx))
	time.Sleep(300 * time.Millisecond) // authentication takes 300ms
	err := search(ctx)
	fmt.Println("handler gets:", err)
}
