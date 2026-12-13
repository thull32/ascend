// Command cause shows what Err and Cause report for a context cancelled with
// a cause, and for a deadline that carries one.
package main

import (
	"context"
	"errors"
	"fmt"
	"time"
)

var errShardDown = errors.New("shard 3 unavailable")

func main() {
	ctx, cancel := context.WithCancelCause(context.Background())
	child, stop := context.WithCancel(ctx) // a context derived further down
	defer stop()
	cancel(fmt.Errorf("fan-out aborted: %w", errShardDown))
	fmt.Println("Err:  ", child.Err())
	fmt.Println("Cause:", context.Cause(child))
	fmt.Println("errors.Is(Cause, errShardDown):", errors.Is(context.Cause(child), errShardDown))

	slow, cancelSlow := context.WithTimeoutCause(context.Background(), 10*time.Millisecond,
		errors.New("inventory lookup exceeded its 10ms budget"))
	defer cancelSlow()
	<-slow.Done()
	fmt.Println("Err:  ", slow.Err())
	fmt.Println("Cause:", context.Cause(slow))
}
