// Jobq-worker claims jobs from one queue of a jobq server and runs them.
// SPEC.md describes the environment variables that configure it and the
// kinds of job it knows.
package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/url"
	"os"
	"os/signal"
	"syscall"

	"example.com/jobq/internal/env"
	"example.com/jobq/internal/job"
	"example.com/jobq/internal/worker"
)

func main() {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	if err := run(ctx, os.Getenv, os.Stdout); err != nil {
		fmt.Fprintf(os.Stderr, "jobq-worker: %v\n", err)
		os.Exit(1)
	}
}

func loadConfig(getenv func(string) string) (worker.Config, slog.Level, error) {
	e := env.New(getenv)
	cfg := worker.Config{
		URL:             e.Required("JOBQ_URL"),
		Queue:           e.Required("JOBQ_QUEUE"),
		ID:              e.String("JOBQ_WORKER_ID", defaultID()),
		Concurrency:     e.Int("JOBQ_CONCURRENCY", 4, 1, job.ClaimLimit),
		Lease:           e.Seconds("JOBQ_LEASE_SECONDS", 30, 1, 3600),
		Poll:            e.Millis("JOBQ_POLL_MS", 200, 10, 60_000),
		ShutdownTimeout: e.Millis("JOBQ_SHUTDOWN_TIMEOUT_MS", 10_000, 0, 3_600_000),
	}
	level := e.LogLevel("JOBQ_LOG_LEVEL")
	var errs []error
	if u, err := url.Parse(cfg.URL); cfg.URL != "" && (err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "") {
		errs = append(errs, fmt.Errorf("JOBQ_URL: %q is not an http:// or https:// URL", cfg.URL))
	}
	if cfg.Queue != "" {
		if err := job.ValidateQueue(cfg.Queue); err != nil {
			errs = append(errs, fmt.Errorf("JOBQ_QUEUE: %w", err))
		}
	}
	if err := job.ValidateWorker(cfg.ID); err != nil {
		errs = append(errs, fmt.Errorf("JOBQ_WORKER_ID: %w", err))
	}
	return cfg, level, errors.Join(append([]error{e.Err()}, errs...)...)
}

// defaultID names the worker after its host and process, which is unique
// enough to tell workers apart in leases and logs.
func defaultID() string {
	host, err := os.Hostname()
	if err != nil {
		host = "worker"
	}
	return fmt.Sprintf("%s-%d", host, os.Getpid())
}

// run works until ctx is cancelled, then drains. It returns an error only for
// an invalid configuration.
func run(ctx context.Context, getenv func(string) string, stdout io.Writer) error {
	cfg, level, err := loadConfig(getenv)
	if err != nil {
		return fmt.Errorf("invalid configuration:\n%w", err)
	}
	logger := slog.New(slog.NewJSONHandler(stdout, &slog.HandlerOptions{Level: level}))
	logger.Info("starting", "url", cfg.URL, "queue", cfg.Queue, "worker", cfg.ID, "concurrency", cfg.Concurrency)
	// Each request carries its own deadline (see the worker's client), so the
	// default client's lack of a timeout is not a hole.
	worker.New(cfg, http.DefaultClient, logger).Run(ctx)
	return nil
}
