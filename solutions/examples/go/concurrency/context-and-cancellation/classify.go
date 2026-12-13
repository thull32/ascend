// Command classify decides how loudly to report a request's error, telling a
// client that went away from a deadline and from an internal cancellation.
package main

import (
	"context"
	"errors"
	"fmt"
	"net"
)

// outcome reports how a handler should log err, given the request's context.
func outcome(reqCtx context.Context, err error) string {
	switch {
	case err == nil:
		return "ok"
	case errors.Is(err, context.Canceled) && reqCtx.Err() != nil:
		return "info: the client went away" // not our failure: no alert
	case errors.Is(err, context.DeadlineExceeded):
		return "warn: out of time: " + err.Error() // a latency problem: count it
	default:
		return "error: " + err.Error() // includes a Canceled nobody asked for
	}
}

func main() {
	gone, cancel := context.WithCancel(context.Background())
	cancel() // the client disconnected
	alive := context.Background()

	fmt.Println(outcome(gone, fmt.Errorf("build report: %w", context.Canceled)))
	fmt.Println(outcome(alive, fmt.Errorf("build report: %w", context.DeadlineExceeded)))
	fmt.Println(outcome(alive, fmt.Errorf("build report: %w", context.Canceled)))

	var ne net.Error
	fmt.Println("DeadlineExceeded is a net.Error timeout:", errors.As(context.DeadlineExceeded, &ne) && ne.Timeout())
	err := fmt.Errorf("build report: %w", context.Canceled)
	fmt.Println(err == context.Canceled, errors.Is(err, context.Canceled))
}
