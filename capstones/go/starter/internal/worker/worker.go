// Package worker claims jobs from a jobq server over HTTP and runs them, a
// bounded number at a time, keeping their leases alive while they run.
package worker

import (
	"context"
	"log/slog"
	"net/http"
	"time"
)

// Config says what a Worker works on and how.
type Config struct {
	URL             string // the jobq server, e.g. http://127.0.0.1:8080
	Queue           string
	ID              string // the worker's name in the server's leases
	Concurrency     int    // the most jobs held at once
	Lease           time.Duration
	Poll            time.Duration // the wait after a claim that found less than it asked for
	ShutdownTimeout time.Duration // how long Run waits for running jobs once asked to stop
}

// A Worker runs the jobs of one queue.
type Worker struct {
	// TODO(milestone 4)
}

// New returns a Worker that calls the server with httpClient and logs to
// logger.
func New(cfg Config, httpClient *http.Client, logger *slog.Logger) *Worker {
	panic("TODO(milestone 4)")
}

// Run claims and runs jobs until ctx is cancelled. Then it stops claiming and
// waits for the jobs it holds to finish, for up to the shutdown timeout,
// after which it cancels them and returns: their leases will expire and
// another worker will run them again.
//
// While a job runs, it is heartbeated every third of a lease; if the server
// answers lease_lost, the job is cancelled and nothing is reported for it.
// Every goroutine Run starts has ended when it returns.
func (w *Worker) Run(ctx context.Context) {
	panic("TODO(milestone 4): golang.org/x/sync/semaphore bounds the jobs held, claims included")
}
