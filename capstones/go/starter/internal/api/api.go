// Package api serves jobq's HTTP API (see SPEC.md) over a Store.
package api

import (
	"context"
	"encoding/json"
	"log/slog"
	"net/http"
	"time"
	"uuid"

	"example.com/jobq/internal/job"
)

// A Store keeps jobs and applies the rules of package job to them atomically.
//
// Methods that act on one job return job.ErrNotFound if there is no such job,
// and the errors of the job method they apply (job.ErrLeaseLost, ...).
// Methods may return any other error for a failure of the store itself; one
// that wraps context.DeadlineExceeded means the store did not answer in time.
type Store interface {
	// Enqueue creates a job from a valid spec and reports true, or, if the
	// spec's idempotency key was used before on the queue with the same
	// fingerprint, returns that job and false. A key used with another
	// fingerprint is job.ErrIdempotencyConflict.
	Enqueue(ctx context.Context, spec job.Spec) (j job.Job, created bool, err error)
	Get(ctx context.Context, id uuid.UUID) (job.Job, error)
	Cancel(ctx context.Context, id uuid.UUID) (job.Job, error)
	// Claim buries the queue's jobs whose leases expired on their last
	// attempt, then hands up to limit ready jobs to worker, in
	// job.ClaimOrder. Concurrent claims never return the same job and never
	// wait for one another.
	Claim(ctx context.Context, queue, worker string, limit int, lease time.Duration) (claimed, expired []job.Job, err error)
	Heartbeat(ctx context.Context, id uuid.UUID, worker string, lease time.Duration) (job.Job, error)
	Complete(ctx context.Context, id uuid.UUID, worker string, result json.RawMessage) (job.Job, error)
	Fail(ctx context.Context, id uuid.UUID, worker, msg string, retry bool) (job.Job, error)
	Stats(ctx context.Context, queue string) (job.Stats, error)
	// Ping reports whether the store can serve requests.
	Ping(ctx context.Context) error
}

// Server is the HTTP API. It is an http.Handler.
type Server struct {
	// TODO(milestone 2): the store, the logger, the routed handler.
	// TODO(milestone 4): whether the server is shutting down.
	// TODO(milestone 5): the metrics.
}

// New returns a Server over store that logs to logger. Log records written
// while serving a request carry its id.
func New(store Store, logger *slog.Logger) *Server {
	panic("TODO(milestone 2): build the routes and wrap them in observe")
}

func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	panic("TODO(milestone 2)")
}

// BeginShutdown makes /readyz fail, so that load balancers stop sending
// requests while the ones in flight finish.
func (s *Server) BeginShutdown() {
	panic("TODO(milestone 4)")
}

// A handlerFunc serves a request or returns the error to answer it with, so
// that errors are mapped to responses in one place (Server.writeError).
type handlerFunc func(w http.ResponseWriter, r *http.Request) error

// routes returns a mux with every endpoint of SPEC.md. An unknown path, and a
// known path with a method it does not take, must also answer in the API's
// error format: ServeMux's own 404 and 405 are plain text.
func (s *Server) routes() *http.ServeMux {
	panic("TODO(milestone 2): one pattern per endpoint, \"POST /v1/queues/{queue}/jobs\" and so on")
}

// adapt turns a handlerFunc into an http.Handler that answers its error.
func (s *Server) adapt(h handlerFunc) http.Handler {
	panic("TODO(milestone 2)")
}
