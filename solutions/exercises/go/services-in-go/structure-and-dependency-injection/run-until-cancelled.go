package exercise

import (
	"context"
	"errors"
	"net/http"
	"sync/atomic"
	"time"

	"golang.org/x/sync/errgroup"
)

// Server is the part of *http.Server that Run uses.
type Server interface {
	ListenAndServe() error
	Shutdown(ctx context.Context) error
}

// Run serves srv and runs worker (a background loop, such as expiring unpaid
// orders) until ctx is cancelled, then shuts both down. ready is what the
// readiness probe reports. If the server or the worker fails, Run stops the
// other and returns the first error.
func Run(ctx context.Context, srv Server, ready *atomic.Bool, worker func(context.Context) error, shutdownTimeout time.Duration) error {
	ready.Store(true) // before the goroutines, so a failure cannot be overwritten
	g, ctx := errgroup.WithContext(ctx)
	g.Go(func() error {
		if err := srv.ListenAndServe(); !errors.Is(err, http.ErrServerClosed) {
			return err
		}
		return nil
	})
	g.Go(func() error { return worker(ctx) })
	g.Go(func() error {
		<-ctx.Done() // cancelled by the caller, or by a failure above
		ready.Store(false)
		sctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), shutdownTimeout)
		defer cancel()
		return srv.Shutdown(sctx)
	})
	return g.Wait()
}
