// Command report_habit is the lesson's opening habit: a service that keeps a
// context in a struct field, starts a fresh timeout from it, and sleeps
// between retries. It serves one request whose client gives up after 150ms
// and reports how long the server kept working.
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
	ctx   context.Context // set once, in NewReportService
	query func(ctx context.Context, userID string) (Report, error)
}

func NewReportService(query func(context.Context, string) (Report, error)) *ReportService {
	return &ReportService{ctx: context.Background(), query: query}
}

// Build gives the report five seconds, and retries twice with a backoff.
func (s *ReportService) Build(userID string) (Report, error) {
	ctx, cancel := context.WithTimeout(s.ctx, 5*time.Second)
	defer cancel()
	var err error
	for attempt := range 3 {
		var r Report
		if r, err = s.query(ctx, userID); err == nil {
			return r, nil
		}
		time.Sleep(100 * time.Millisecond << attempt) // back off: 100ms, 200ms, 400ms
	}
	return Report{}, err
}

func main() {
	finished := make(chan string, 1)
	mux := http.NewServeMux()
	mux.HandleFunc("GET /report", func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		svc := NewReportService(newQuery())
		rep, err := svc.Build(r.URL.Query().Get("user"))
		finished <- fmt.Sprintf("server: Build returned after %v: %v, %v", time.Since(start).Round(10*time.Millisecond), rep, err)
	})
	srv := &http.Server{Addr: "127.0.0.1:47311", Handler: mux}
	go srv.ListenAndServe()
	time.Sleep(50 * time.Millisecond) // let the listener start

	client := &http.Client{Timeout: 150 * time.Millisecond}
	_, err := client.Get("http://127.0.0.1:47311/report?user=42")
	fmt.Println("client:", err)
	fmt.Println(<-finished)
	srv.Close()
}
