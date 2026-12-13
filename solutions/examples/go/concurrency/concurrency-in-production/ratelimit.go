// Command ratelimit shows golang.org/x/time/rate's three ways to take a token
// from a bucket of 5 refilled at 10 a second: Allow (take one now or say no),
// Wait (block until one is available or the context ends) and Reserve (book
// one and learn how long to wait).
package main

import (
	"context"
	"fmt"
	"time"

	"golang.org/x/time/rate"
)

func main() {
	start := time.Now()
	ms := func() int64 { return time.Since(start).Milliseconds() }

	// Allow: for shedding. The burst of 5 passes, the rest are refused.
	lim := rate.NewLimiter(10, 5)
	allowed := 0
	for range 20 {
		if lim.Allow() {
			allowed++
		}
	}
	fmt.Printf("Allow: %d of 20 immediate calls allowed\n", allowed)

	// Wait: for a client that must stay under a partner's rate limit.
	lim = rate.NewLimiter(10, 5)
	for i := range 8 {
		if err := lim.Wait(context.Background()); err != nil {
			panic(err)
		}
		fmt.Printf("Wait: call %d at %3d ms\n", i+1, ms()/10*10)
	}

	// Wait gives up at once if the context ends before a token would arrive.
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	for range 3 {
		lim.Wait(ctx) // drains what is left
	}
	fmt.Println("Wait with 50ms left:", lim.Wait(ctx))

	// Reserve: book a token and decide what to do with the delay.
	lim = rate.NewLimiter(10, 1)
	lim.Allow()
	r := lim.Reserve()
	fmt.Printf("Reserve: OK %v, delay %v\n", r.OK(), r.Delay().Round(10*time.Millisecond))
	r.Cancel() // not going to use it: give the token back
}
