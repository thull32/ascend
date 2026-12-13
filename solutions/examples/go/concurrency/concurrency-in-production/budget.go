// Command budget shows a request's time budget shrinking down the call
// chain: http.TimeoutHandler gives the whole request 800ms, and each call
// gets its own cap, which can only shorten what the request has left.
package main

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"time"
)

func left(ctx context.Context) time.Duration {
	dl, ok := ctx.Deadline()
	if !ok {
		return -1 // no deadline at all
	}
	return time.Until(dl).Round(10 * time.Millisecond)
}

// call stands in for a dependency that takes d unless its context ends first.
func call(ctx context.Context, name string, d time.Duration) error {
	fmt.Printf("  %-9s starts with %v left\n", name, left(ctx))
	select {
	case <-time.After(d):
		return nil
	case <-ctx.Done():
		return fmt.Errorf("%s: %w", name, ctx.Err())
	}
}

func checkout(dbTime time.Duration) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		ctx := r.Context() // carries TimeoutHandler's deadline
		fmt.Printf("  handler   starts with %v left\n", left(ctx))

		authCtx, cancel := context.WithTimeout(ctx, 100*time.Millisecond)
		err := call(authCtx, "auth", 50*time.Millisecond)
		cancel()
		if err != nil {
			http.Error(w, "auth unavailable", http.StatusServiceUnavailable)
			return
		}

		dbCtx, cancel := context.WithTimeout(ctx, 2*time.Second) // a cap above what is left: the earlier deadline wins
		defer cancel()
		if err := call(dbCtx, "database", dbTime); err != nil {
			fmt.Println("  handler sees:", err)
			return // the client already has its 503
		}
		fmt.Fprintln(w, "order placed")
	}
}

func main() {
	for _, db := range []time.Duration{200 * time.Millisecond, time.Second} {
		fmt.Printf("database takes %v:\n", db)
		h := http.TimeoutHandler(checkout(db), 800*time.Millisecond, "checkout timed out\n")
		rec := httptest.NewRecorder()
		start := time.Now()
		h.ServeHTTP(rec, httptest.NewRequest("POST", "/checkout", nil))
		fmt.Printf("  client gets %d %q after %v\n", rec.Code, rec.Body.String(), time.Since(start).Round(10*time.Millisecond))
		time.Sleep(50 * time.Millisecond) // let the handler goroutine print what it saw
	}
}
