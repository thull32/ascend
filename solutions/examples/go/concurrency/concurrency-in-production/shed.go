// Command shed offers 1,000 requests a second for 2 seconds to a handler
// whose downstream can serve 500 a second (10 at a time, 20ms each), first
// with no limit and then shedding with a semaphore of 20 and a 503.
package main

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"slices"
	"sync"
	"sync/atomic"
	"time"
)

// downstream serves 10 calls at a time, 20ms each; the rest wait for a slot,
// as callers of a connection pool do.
var downstream = make(chan struct{}, 10)

func callDownstream() {
	downstream <- struct{}{}
	time.Sleep(20 * time.Millisecond)
	<-downstream
}

// unlimited is the habit: every request waits for the downstream.
func unlimited(w http.ResponseWriter, r *http.Request) {
	callDownstream()
	w.WriteHeader(http.StatusOK)
}

// shedding admits at most cap(sem) requests at a time and answers the rest
// at once with 503, telling the client when to retry.
func shedding(sem chan struct{}, next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		select {
		case sem <- struct{}{}:
			defer func() { <-sem }()
			next(w, r)
		default:
			w.Header().Set("Retry-After", "1")
			http.Error(w, "overloaded, retry later", http.StatusServiceUnavailable)
		}
	}
}

func load(h http.HandlerFunc) {
	var (
		mu                 sync.Mutex
		served             []time.Duration
		rejected           int
		inFlight, maxAlive atomic.Int64
		wg                 sync.WaitGroup
	)
	tick := time.NewTicker(time.Millisecond) // 1,000 arrivals a second
	defer tick.Stop()
	for range 2000 {
		<-tick.C
		wg.Go(func() {
			n := inFlight.Add(1)
			defer inFlight.Add(-1)
			for m := maxAlive.Load(); n > m && !maxAlive.CompareAndSwap(m, n); m = maxAlive.Load() {
			}
			start := time.Now()
			rec := httptest.NewRecorder()
			h(rec, httptest.NewRequest("GET", "/report", nil))
			mu.Lock()
			defer mu.Unlock()
			if rec.Code == http.StatusOK {
				served = append(served, time.Since(start))
			} else {
				rejected++
			}
		})
	}
	wg.Wait()
	slices.Sort(served)
	fmt.Printf("  served %d, rejected %d, requests in flight at most %d\n", len(served), rejected, maxAlive.Load())
	fmt.Printf("  latency of served requests: p50 %v, p99 %v, max %v\n",
		served[len(served)/2].Round(time.Millisecond), served[len(served)*99/100].Round(time.Millisecond),
		served[len(served)-1].Round(time.Millisecond))
}

func main() {
	fmt.Println("no limit:")
	load(unlimited)
	fmt.Println("shedding beyond 20 in flight:")
	load(shedding(make(chan struct{}, 20), unlimited))
}
