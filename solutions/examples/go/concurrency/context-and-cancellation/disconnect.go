// aux: how soon net/http cancels a handler's context after the client goes away, and what Cause reports
package main

import (
	"context"
	"fmt"
	"net/http"
	"slices"
	"time"
)

func main() {
	type obs struct {
		at    time.Time
		cause error
	}
	seen := make(chan obs, 1)
	mux := http.NewServeMux()
	mux.HandleFunc("GET /slow", func(w http.ResponseWriter, r *http.Request) {
		<-r.Context().Done()
		seen <- obs{time.Now(), context.Cause(r.Context())}
	})
	srv := &http.Server{Addr: "127.0.0.1:47313", Handler: mux}
	go srv.ListenAndServe()
	time.Sleep(50 * time.Millisecond)

	var lags []time.Duration
	var cause error
	for range 20 {
		ctx, cancel := context.WithCancel(context.Background())
		req, _ := http.NewRequestWithContext(ctx, "GET", "http://127.0.0.1:47313/slow", nil)
		go func() { time.Sleep(20 * time.Millisecond); cancel() }()
		_, err := http.DefaultClient.Do(req)
		gaveUp := time.Now()
		o := <-seen
		lags = append(lags, o.at.Sub(gaveUp))
		cause = o.cause
		_ = err
	}
	slices.Sort(lags)
	fmt.Printf("handler saw ctx.Done() after the client gave up: median %v, max %v\n", lags[len(lags)/2], lags[len(lags)-1])
	fmt.Println("context.Cause(r.Context()):", cause)
	srv.Close()
}
