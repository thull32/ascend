// Package worker claims jobs from a jobq server over HTTP and runs them, a
// bounded number at a time, keeping their leases alive while they run.
package worker

import (
	"context"
	"errors"
	"log/slog"
	"net/http"
	"strings"
	"sync"
	"time"

	"golang.org/x/sync/semaphore"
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
	cfg    Config
	client *client
	logger *slog.Logger
}

// New returns a Worker that calls the server with httpClient and logs to
// logger.
func New(cfg Config, httpClient *http.Client, logger *slog.Logger) *Worker {
	return &Worker{
		cfg: cfg,
		client: &client{
			http:   httpClient,
			base:   strings.TrimSuffix(cfg.URL, "/"),
			queue:  cfg.Queue,
			worker: cfg.ID,
		},
		logger: logger.With("queue", cfg.Queue, "worker", cfg.ID),
	}
}

// The causes with which a job's context is cancelled, which its log line
// names: the server said its lease is gone, or the worker's shutdown timeout
// ran out before the job finished.
var (
	errLeaseLost       = errors.New("lease lost")
	errShutdownTimeout = errors.New("the shutdown timeout ran out")
)

// Run claims and runs jobs until ctx is cancelled. Then it stops claiming and
// waits for the jobs it holds to finish, for up to the shutdown timeout,
// after which it cancels them and returns: their leases will expire and
// another worker will run them again.
func (w *Worker) Run(ctx context.Context) {
	// Jobs outlive ctx: cancelling it only stops the claiming. They stop
	// when they finish, or when the drain below times out.
	jobCtx, cancelJobs := context.WithCancelCause(context.WithoutCancel(ctx))
	defer cancelJobs(nil)

	// A slot is held by each running job, and by each job being claimed.
	slots := semaphore.NewWeighted(int64(w.cfg.Concurrency))
	var running sync.WaitGroup
	for ctx.Err() == nil {
		// Wait for a free slot, then take every other free one: the claim
		// asks for that many jobs.
		if err := slots.Acquire(ctx, 1); err != nil {
			break // ctx is done
		}
		n := 1
		for n < w.cfg.Concurrency && slots.TryAcquire(1) {
			n++
		}
		// A claim the server has granted must reach us even if ctx is
		// cancelled meanwhile, or its jobs would sit out their leases.
		jobs, err := w.client.claim(context.WithoutCancel(ctx), n, w.cfg.Lease)
		if err != nil {
			w.logger.Warn("claim failed", "error", err)
		}
		slots.Release(int64(n - len(jobs)))
		for _, j := range jobs {
			running.Go(func() {
				defer slots.Release(1)
				w.process(jobCtx, j)
			})
		}
		if len(jobs) < n {
			select {
			case <-ctx.Done():
			case <-time.After(w.cfg.Poll):
			}
		}
	}

	w.logger.Info("draining: waiting for running jobs", "timeout", w.cfg.ShutdownTimeout.String())
	// Holding every slot means every job has finished.
	drainCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), w.cfg.ShutdownTimeout)
	defer cancel()
	if err := slots.Acquire(drainCtx, int64(w.cfg.Concurrency)); err != nil {
		w.logger.Warn("drain timed out: cancelling running jobs, which are left to their leases")
		cancelJobs(errShutdownTimeout)
	}
	running.Wait()
	w.logger.Info("stopped")
}

// process runs one job while heartbeating its lease, then reports the
// outcome, unless the job was cancelled first.
func (w *Worker) process(ctx context.Context, j claimedJob) {
	logger := w.logger.With("job_id", j.ID, "attempt", j.Attempt)
	ctx, cancel := context.WithCancelCause(ctx)
	defer cancel(nil)

	var heartbeats sync.WaitGroup
	heartbeats.Go(func() { w.heartbeat(ctx, j.ID, cancel, logger) })
	result, err := handle(ctx, j)
	stopped := context.Cause(ctx) // non-nil if the job was cancelled before it returned
	cancel(nil)
	heartbeats.Wait()

	if stopped != nil {
		// Reporting would be refused (lease lost) or premature (shutting
		// down): the job is left to its lease, and will run again.
		logger.Warn("job cancelled", "cause", stopped.Error())
		return
	}
	// The job's context is cancelled now; the report needs one of its own.
	reportCtx := context.WithoutCancel(ctx)
	if err != nil {
		_, isPermanent := errors.AsType[*permanentError](err)
		logger.Info("job failed", "error", err, "retry", !isPermanent)
		err = w.client.fail(reportCtx, j.ID, err.Error(), !isPermanent)
	} else {
		logger.Info("job succeeded")
		err = w.client.complete(reportCtx, j.ID, result)
	}
	if err != nil {
		logger.Warn("reporting the outcome failed: the job is left to its lease", "error", err)
	}
}

// heartbeat extends the job's lease every third of a lease until ctx is
// done. If the server says the lease is lost, it cancels the job.
func (w *Worker) heartbeat(ctx context.Context, id string, cancel context.CancelCauseFunc, logger *slog.Logger) {
	tick := time.NewTicker(w.cfg.Lease / 3)
	defer tick.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-tick.C:
		}
		err := w.client.heartbeat(ctx, id, w.cfg.Lease)
		switch {
		case err == nil, ctx.Err() != nil:
		case isLeaseLost(err):
			logger.Warn("lease lost: cancelling the job")
			cancel(errLeaseLost)
			return
		default:
			logger.Warn("heartbeat failed; retrying at the next tick", "error", err)
		}
	}
}
