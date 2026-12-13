// Jobq serves the jobq HTTP API, a durable job queue on Postgres. SPEC.md
// describes the API and the environment variables that configure it.
package main

import (
	"context"
	"fmt"
	"io"
	"os"
	"os/signal"
	"syscall"
)

func main() {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	if err := run(ctx, os.Getenv, os.Stdout); err != nil {
		fmt.Fprintf(os.Stderr, "jobq: %v\n", err)
		os.Exit(1)
	}
}

// run serves until ctx is cancelled, then shuts down gracefully. It returns an
// error only if the server could not start or stopped by itself.
//
// Milestone 2: serve api.New(memstore.New(...), logger) on JOBQ_ADDR with an
// http.Server, backing off from JOBQ_BACKOFF_SCALE_MS (read with getenv; the
// starter README lists which variables each milestone needs). Milestone 3: connect to DATABASE_URL, apply the migrations and
// use pgstore. Milestone 4: on ctx's cancellation, shut down as SPEC.md says.
// Milestone 5: read and validate every variable with package env, and log
// JSON to stdout.
func run(ctx context.Context, getenv func(string) string, stdout io.Writer) error {
	panic("TODO(milestone 2)")
}
