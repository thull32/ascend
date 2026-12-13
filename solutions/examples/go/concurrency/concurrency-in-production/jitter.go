// Command jitter shows a periodic loop with jitter, and simulates 1,000
// replicas, all started by one deploy, refreshing a shared cache every 60s:
// the busiest second in the first ten minutes, with and without jitter.
package main

import (
	"context"
	"fmt"
	"math/rand/v2"
	"time"
)

// jittered returns d plus or minus up to frac of d, uniformly.
func jittered(d time.Duration, frac float64) time.Duration {
	return time.Duration(float64(d) * (1 + frac*(2*rand.Float64()-1)))
}

// refreshLoop calls refresh about every period until ctx is cancelled. Each
// wait is drawn afresh, so replicas that start together drift apart.
func refreshLoop(ctx context.Context, period time.Duration, refresh func()) {
	t := time.NewTimer(jittered(period, 0.1))
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			refresh()
			t.Reset(jittered(period, 0.1))
		}
	}
}

// busiestSecond simulates replicas that each wait next() between refreshes
// and returns the most refreshes that land in one second.
func busiestSecond(replicas int, horizon time.Duration, next func() time.Duration) int {
	perSecond := map[int64]int{}
	for range replicas {
		for at := next(); at < horizon; at += next() {
			perSecond[int64(at/time.Second)]++
		}
	}
	most := 0
	for _, n := range perSecond {
		most = max(most, n)
	}
	return most
}

func main() {
	const replicas, horizon = 1000, 10 * time.Minute
	fixed := func() time.Duration { return time.Minute }
	fmt.Println("busiest second, fixed 60s ticker: ", busiestSecond(replicas, horizon, fixed))
	for _, frac := range []float64{0.1, 0.5} {
		next := func() time.Duration { return jittered(time.Minute, frac) }
		fmt.Printf("busiest second, 60s ± %2.0f%% jitter: %d\n", frac*100, busiestSecond(replicas, horizon, next))
	}

	ctx, cancel := context.WithTimeout(context.Background(), 350*time.Millisecond)
	defer cancel()
	n := 0
	refreshLoop(ctx, 100*time.Millisecond, func() { n++ })
	fmt.Println("refreshes in 350ms with a 100ms period:", n)
}
