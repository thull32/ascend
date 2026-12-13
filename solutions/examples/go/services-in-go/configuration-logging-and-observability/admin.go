// Command admin serves a service's three listeners: the public API, an
// internal port for metrics and health checks (reachable by the platform,
// not routed by the load balancer), and pprof on loopback only.
//
//	go run admin.go -addr 127.0.0.1:47461 -admin-addr 127.0.0.1:47462 -pprof-addr 127.0.0.1:47463
package main

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"log/slog"
	"net/http"
	"net/http/pprof"
	"os"
	"sync/atomic"
	"time"

	"github.com/prometheus/client_golang/prometheus"
	"github.com/prometheus/client_golang/prometheus/collectors"
	"github.com/prometheus/client_golang/prometheus/promhttp"
)

// pinger is the one thing readiness needs from the database (*sql.DB and
// *pgxpool.Pool both have it).
type pinger interface {
	PingContext(ctx context.Context) error
}

// health answers the platform's two questions. draining is set when shutdown
// starts, so readiness fails before the listener closes.
type health struct {
	db       pinger
	draining atomic.Bool
}

// live reports that the process can serve HTTP at all. It checks nothing
// else: a database outage must not make the platform restart every replica.
func (h *health) live(w http.ResponseWriter, r *http.Request) {
	w.Write([]byte("ok\n"))
}

// ready reports whether this replica should receive traffic now.
func (h *health) ready(w http.ResponseWriter, r *http.Request) {
	if h.draining.Load() {
		http.Error(w, "draining", http.StatusServiceUnavailable)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), time.Second)
	defer cancel()
	if err := h.db.PingContext(ctx); err != nil {
		http.Error(w, "database unavailable", http.StatusServiceUnavailable)
		return
	}
	w.Write([]byte("ok\n"))
}

// adminMux serves what the platform reads: metrics and the two probes.
func adminMux(reg *prometheus.Registry, h *health) *http.ServeMux {
	mux := http.NewServeMux()
	mux.Handle("GET /metrics", promhttp.HandlerFor(reg, promhttp.HandlerOpts{}))
	mux.HandleFunc("GET /livez", h.live)
	mux.HandleFunc("GET /readyz", h.ready)
	return mux
}

// pprofMux mounts the profiling handlers explicitly, on a mux of our own.
func pprofMux() *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /debug/pprof/", pprof.Index) // heap, goroutine, allocs, block, mutex, ...
	mux.HandleFunc("GET /debug/pprof/cmdline", pprof.Cmdline)
	mux.HandleFunc("GET /debug/pprof/profile", pprof.Profile) // CPU, ?seconds=30
	mux.HandleFunc("GET /debug/pprof/symbol", pprof.Symbol)
	mux.HandleFunc("GET /debug/pprof/trace", pprof.Trace) // execution trace
	return mux
}

// fakeDB fails its ping while down is set, to show readiness changing.
type fakeDB struct{ down atomic.Bool }

func (db *fakeDB) PingContext(context.Context) error {
	if db.down.Load() {
		return errors.New("connection refused")
	}
	return nil
}

func main() {
	addr := flag.String("addr", "127.0.0.1:47461", "public API")
	adminAddr := flag.String("admin-addr", "127.0.0.1:47462", "metrics and probes; not routed publicly")
	pprofAddr := flag.String("pprof-addr", "127.0.0.1:47463", "profiling; loopback only")
	flag.Parse()
	logger := slog.New(slog.NewJSONHandler(os.Stderr, nil))

	reg := prometheus.NewRegistry()
	reg.MustRegister(collectors.NewGoCollector(), collectors.NewProcessCollector(collectors.ProcessCollectorOpts{}))
	db := &fakeDB{}
	h := &health{db: db}

	api := http.NewServeMux()
	api.HandleFunc("GET /orders/{id}", func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprintf(w, "order %s\n", r.PathValue("id"))
	})
	// Demonstration only: flip the fake database and the draining flag.
	api.HandleFunc("POST /demo/db-down", func(w http.ResponseWriter, r *http.Request) { db.down.Store(true) })
	api.HandleFunc("POST /demo/drain", func(w http.ResponseWriter, r *http.Request) { h.draining.Store(true) })

	for _, s := range []struct {
		addr string
		h    http.Handler
	}{{*addr, api}, {*adminAddr, adminMux(reg, h)}, {*pprofAddr, pprofMux()}} {
		srv := &http.Server{Addr: s.addr, Handler: s.h, ReadHeaderTimeout: 5 * time.Second}
		go func() {
			if err := srv.ListenAndServe(); err != nil {
				logger.Error("listener stopped", "addr", srv.Addr, "err", err)
				os.Exit(1)
			}
		}()
	}
	logger.Info("serving", "addr", *addr, "admin_addr", *adminAddr, "pprof_addr", *pprofAddr)
	select {}
}
