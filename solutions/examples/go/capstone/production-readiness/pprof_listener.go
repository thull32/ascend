// Package pprofexample is the profiling listener this lesson added to a copy
// of the jobq reference's cmd/jobq to take its CPU profile: the runtime's
// profiles on a loopback address of their own, beside the API's listener.
package pprofexample

import (
	"log/slog"
	"net/http"
	"net/http/pprof"
	"time"
)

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

// StartPprof is the hook in jobq's run, right after the logger is built.
func StartPprof(getenv func(string) string, logger *slog.Logger) {
	if addr := getenv("JOBQ_PPROF_ADDR"); addr != "" {
		go servePprof(addr, logger) // process-lifetime, on purpose
	}
}
