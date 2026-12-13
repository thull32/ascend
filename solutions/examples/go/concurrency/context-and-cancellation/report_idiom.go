// Command report_idiom is the opening fixed: Build takes the caller's context
// as its first parameter, derives its timeout from it, and waits out the
// backoff in a select. It serves one request whose client gives up after
// 150ms and reports how long the server kept working.
package main

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"time"
)

type Report struct{ UserID string }

var errLagging = errors.New("replica lagging")

// query stands in for a database call that honours its context, as
// QueryContext does: it takes 300ms and fails the first two times it is
// called for a request.
func newQuery() func(ctx context.Context, userID string) (Report, error) {
	calls := 0
	return func(ctx context.Context, userID string) (Report, error) {
		calls++
		select {
		case <-time.After(300 * time.Millisecond):
			if calls < 3 {
				return Report{}, errLagging
			}
			return Report{UserID: userID}, nil
		case <-ctx.Done():
			return Report{}, ctx.Err()
		}
	}
}

type ReportService struct {
	query func(ctx context.Context, userID string) (Report, error)
}

// Build gives the report at most five seconds, never more than its caller
// has left, and retries twice with a backoff. It stops when ctx is done.
func (s *ReportService) Build(ctx context.Context, userID string) (Report, error) {
	ctx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	var err error
	for attempt := range 3 {
		var r Report
		if r, err = s.query(ctx, userID); err == nil {
			return r, nil
		}
		select {
		case <-time.After(100 * time.Millisecond << attempt): // back off: 100ms, 200ms, 400ms
		case <-ctx.Done():
			return Report{}, fmt.Errorf("build report for %s: %w", userID, ctx.Err())
		}
	}
	return Report{}, err
}

func main() {
	finished := make(chan string, 1)
	mux := http.NewServeMux()
	mux.HandleFunc("GET /report", func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		svc := &ReportService{query: newQuery()}
		rep, err := svc.Build(r.Context(), r.URL.Query().Get("user"))
		finished <- fmt.Sprintf("server: Build returned after %v: %v, %v", time.Since(start).Round(10*time.Millisecond), rep, err)
	})
	srv := &http.Server{Addr: "127.0.0.1:47312", Handler: mux}
	go srv.ListenAndServe()
	time.Sleep(50 * time.Millisecond) // let the listener start

	client := &http.Client{Timeout: 150 * time.Millisecond}
	_, err := client.Get("http://127.0.0.1:47312/report?user=42")
	fmt.Println("client:", err)
	fmt.Println(<-finished)
	srv.Close()
}
