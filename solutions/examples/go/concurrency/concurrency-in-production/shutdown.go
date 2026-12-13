// Command shutdown is a small service that shuts down in order on SIGTERM:
// readiness fails first, the server drains in-flight requests under a
// deadline, then the background worker stops, then dependencies close. With
// -habit it serves with log.Fatal(http.ListenAndServe(...)) instead.
package main

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"log"
	"net/http"
	"os"
	"os/signal"
	"sync"
	"sync/atomic"
	"syscall"
	"time"
)

var start = time.Now()

func logf(format string, args ...any) {
	fmt.Printf("%5.2fs  %s\n", time.Since(start).Seconds(), fmt.Sprintf(format, args...))
}

func routes(ready *atomic.Bool) *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /readyz", func(w http.ResponseWriter, r *http.Request) {
		if !ready.Load() {
			http.Error(w, "shutting down", http.StatusServiceUnavailable)
			return
		}
		fmt.Fprintln(w, "ready")
	})
	mux.HandleFunc("GET /report", func(w http.ResponseWriter, r *http.Request) {
		logf("report: started")
		select {
		case <-time.After(2 * time.Second): // the work
		case <-r.Context().Done():
			return
		}
		fmt.Fprintln(w, "report done")
		logf("report: finished")
	})
	return mux
}

// flush stands in for a background worker that batches writes.
func flush(ctx context.Context) {
	t := time.NewTicker(500 * time.Millisecond)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			logf("worker: flushed the last batch and stopped")
			return
		case <-t.C:
		}
	}
}

func run(addr string) error {
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGTERM, os.Interrupt)
	defer stop()

	var ready atomic.Bool
	srv := &http.Server{
		Addr:              addr,
		Handler:           routes(&ready),
		ReadHeaderTimeout: 5 * time.Second,
		IdleTimeout:       60 * time.Second,
	}

	workerCtx, stopWorker := context.WithCancel(context.Background())
	defer stopWorker() // on every return path; calling it again is harmless
	var workers sync.WaitGroup
	workers.Go(func() { flush(workerCtx) })

	serveErr := make(chan error, 1)
	go func() { serveErr <- srv.ListenAndServe() }()
	ready.Store(true)
	logf("serving on %s", addr)

	select {
	case err := <-serveErr: // failed to start: nothing to drain
		stopWorker()
		workers.Wait()
		return err
	case <-ctx.Done():
	}
	stop() // a second SIGTERM or Ctrl-C now kills the process at once
	logf("SIGTERM: readiness now fails; still serving while the load balancer catches up")

	// 1. Fail readiness and keep serving for a while: endpoints are removed
	//    at the same time as the signal is sent, not before.
	ready.Store(false)
	time.Sleep(1 * time.Second)

	// 2. Stop accepting, close idle connections, wait for in-flight requests.
	//    A fresh context: ctx is already cancelled.
	shutdownCtx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	logf("shutdown: closing listeners, waiting for in-flight requests")
	if err := srv.Shutdown(shutdownCtx); err != nil {
		logf("shutdown: %v; closing the remaining connections", err)
		srv.Close()
	}
	if err := <-serveErr; !errors.Is(err, http.ErrServerClosed) {
		return err
	}
	logf("shutdown: server drained")

	// 3. Stop background work, now that no handler can enqueue more.
	stopWorker()
	workers.Wait()

	// 4. Close dependencies last: a database pool, a message producer.
	logf("dependencies closed; exiting")
	return nil
}

func main() {
	habit := flag.Bool("habit", false, "serve with log.Fatal(http.ListenAndServe(...))")
	flag.Parse()
	if *habit {
		var ready atomic.Bool
		ready.Store(true)
		log.Fatal(http.ListenAndServe("127.0.0.1:47613", routes(&ready)))
	}
	if err := run("127.0.0.1:47613"); err != nil {
		log.Fatal(err)
	}
}
