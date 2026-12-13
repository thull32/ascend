// Package exercise stands in for a learner's file in the grader's tests
// (tests/programs.rs).
package exercise

import (
	"context"
	"encoding/json"
	"net/http"
	"time"
)

// Add is the function under test.
func Add(a, b int) int { return a + b }

// Nth indexes without checking, so a bad index panics in "learner code".
func Nth(v []int, i int) int { return v[i] }

// Depth recurses without a base case that is ever reached.
func Depth(n int) int {
	if n == 0 {
		return 0
	}
	return 1 + Depth(n+1)
}

// SumAll adds numbers from several goroutines over a channel.
func SumAll(ctx context.Context, parts [][]int) (int, error) {
	out := make(chan int)
	for _, p := range parts {
		go func(p []int) {
			s := 0
			for _, x := range p {
				s += x
			}
			select {
			case out <- s:
			case <-ctx.Done():
			}
		}(p)
	}
	total := 0
	for range parts {
		select {
		case s := <-out:
			total += s
		case <-ctx.Done():
			return 0, ctx.Err()
		}
	}
	return total, nil
}

// Slow waits for the context, as a handler with a deadline would.
func Slow(ctx context.Context) error {
	select {
	case <-time.After(10 * time.Second):
		return nil
	case <-ctx.Done():
		return ctx.Err()
	}
}

// Hello is an HTTP handler.
func Hello(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(map[string]string{"hello": r.URL.Query().Get("name")})
}
