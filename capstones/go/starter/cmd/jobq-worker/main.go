// Jobq-worker claims jobs from one queue of a jobq server and runs them.
// SPEC.md describes the environment variables that configure it and the
// kinds of job it knows.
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
		fmt.Fprintf(os.Stderr, "jobq-worker: %v\n", err)
		os.Exit(1)
	}
}

// run works until ctx is cancelled, then drains. It returns an error only for
// an invalid configuration.
//
// Milestone 4: read the configuration (with getenv for now; milestone 5
// writes package env and validates all of it) and run a worker.Worker.
func run(ctx context.Context, getenv func(string) string, stdout io.Writer) error {
	panic("TODO(milestone 4)")
}
