// Command pprof_listener is the profiling listener this lesson added to a
// copy of the jobq reference's cmd/jobq to take its CPU profile, in the same
// shape: main hands run the environment, and run starts the runtime's
// profiles on a loopback address of their own, beside where the API would be.
package main

import (
	"context"
	"io"
	"log/slog"
	"net/http"
	"net/http/pprof"
	"os"
	"os/signal"
	"syscall"
	"time"
)

func main() {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	run(ctx, os.Getenv, os.Stdout)
}

// run is where jobq's run builds its logger and starts serving.
func run(ctx context.Context, getenv func(string) string, stdout io.Writer) {
	logger := slog.New(slog.NewJSONHandler(stdout, nil))
	if addr := getenv("JOBQ_PPROF_ADDR"); addr != "" {
		go servePprof(addr, logger) // process-lifetime, on purpose
	}
	<-ctx.Done() // jobq serves its API here
}

// servePprof serves the runtime's profiles on addr, which should be a
// loopback address: they are for an operator, never for the API's clients.
// It runs for the life of the process.
func servePprof(addr string, logger *slog.Logger) {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /debug/pprof/", pprof.Index)
	mux.HandleFunc("GET /debug/pprof/profile", pprof.Profile)
	mux.HandleFunc("GET /debug/pprof/symbol", pprof.Symbol)
	srv := &http.Server{Addr: addr, Handler: mux, ReadHeaderTimeout: 5 * time.Second}
	if err := srv.ListenAndServe(); err != nil {
		logger.Warn("pprof listener stopped", "error", err)
	}
}
