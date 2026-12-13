// Package api serves jobq's HTTP API (see SPEC.md) over a Store.
package api

import (
	"context"
	"encoding/json"
	"log/slog"
	"net/http"
	"slices"
	"strings"
	"sync/atomic"
	"time"
	"uuid"

	"github.com/prometheus/client_golang/prometheus"
	"github.com/prometheus/client_golang/prometheus/collectors"
	"github.com/prometheus/client_golang/prometheus/promhttp"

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
	store    Store
	logger   *slog.Logger
	metrics  *metrics
	handler  http.Handler
	draining atomic.Bool
}

// New returns a Server over store that logs to logger. Log records written
// while serving a request carry its id.
func New(store Store, logger *slog.Logger) *Server {
	s := &Server{
		store:   store,
		logger:  slog.New(requestIDHandler{logger.Handler()}),
		metrics: newMetrics(),
	}
	s.handler = s.observe(s.routes())
	return s
}

func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	s.handler.ServeHTTP(w, r)
}

// BeginShutdown makes /readyz fail, so that load balancers stop sending
// requests while the ones in flight finish.
func (s *Server) BeginShutdown() {
	s.draining.Store(true)
}

// A handlerFunc serves a request or returns the error to answer it with, so
// that errors are mapped to responses in one place (Server.writeError).
type handlerFunc func(w http.ResponseWriter, r *http.Request) error

func (s *Server) routes() *http.ServeMux {
	routes := []struct {
		method, path string
		handle       handlerFunc
	}{
		{"POST", "/v1/queues/{queue}/jobs", s.enqueue},
		{"POST", "/v1/queues/{queue}/claim", s.claim},
		{"GET", "/v1/queues/{queue}/stats", s.stats},
		{"GET", "/v1/jobs/{id}", s.get},
		{"DELETE", "/v1/jobs/{id}", s.cancel},
		{"POST", "/v1/jobs/{id}/heartbeat", s.heartbeat},
		{"POST", "/v1/jobs/{id}/complete", s.complete},
		{"POST", "/v1/jobs/{id}/fail", s.fail},
		{"GET", "/healthz", s.healthz},
		{"GET", "/readyz", s.readyz},
	}
	mux := http.NewServeMux()
	allowed := make(map[string][]string)
	for _, rt := range routes {
		mux.Handle(rt.method+" "+rt.path, s.adapt(rt.handle))
		allowed[rt.path] = append(allowed[rt.path], rt.method)
	}
	mux.Handle("GET /metrics", promhttp.HandlerFor(s.metrics.registry, promhttp.HandlerOpts{}))
	allowed["/metrics"] = []string{"GET"}

	// ServeMux answers an unknown path or method in plain text. These
	// patterns are less specific than the ones above, so they catch only
	// what those miss, and answer in the API's error format.
	for path, methods := range allowed {
		if slices.Contains(methods, "GET") {
			methods = append(methods, "HEAD")
		}
		slices.Sort(methods)
		allow := strings.Join(methods, ", ")
		mux.Handle(path, s.adapt(func(w http.ResponseWriter, r *http.Request) error {
			w.Header().Set("Allow", allow)
			return errMethodNotAllowed
		}))
	}
	mux.Handle("/", s.adapt(func(w http.ResponseWriter, r *http.Request) error {
		return errNoRoute
	}))
	return mux
}

func (s *Server) adapt(h handlerFunc) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if err := h(w, r); err != nil {
			s.writeError(w, r, err)
		}
	})
}

type metrics struct {
	registry *prometheus.Registry
	requests *prometheus.CounterVec
	duration *prometheus.HistogramVec
	enqueued *prometheus.CounterVec
	finished *prometheus.CounterVec
}

// newMetrics registers the API's metrics in a registry of their own rather
// than Prometheus's global one, so that each Server (each test, too) counts
// only its own requests.
func newMetrics() *metrics {
	m := &metrics{
		registry: prometheus.NewRegistry(),
		requests: prometheus.NewCounterVec(prometheus.CounterOpts{
			Name: "jobq_http_requests_total",
			Help: "HTTP responses, by method, route template and status.",
		}, []string{"method", "route", "status"}),
		duration: prometheus.NewHistogramVec(prometheus.HistogramOpts{
			Name:    "jobq_http_request_duration_seconds",
			Help:    "Time to serve an HTTP request, by method and route template.",
			Buckets: prometheus.DefBuckets,
		}, []string{"method", "route"}),
		enqueued: prometheus.NewCounterVec(prometheus.CounterOpts{
			Name: "jobq_jobs_enqueued_total",
			Help: "Jobs created, by queue.",
		}, []string{"queue"}),
		finished: prometheus.NewCounterVec(prometheus.CounterOpts{
			Name: "jobq_jobs_finished_total",
			Help: "Jobs this process moved into a terminal state, by queue and state.",
		}, []string{"queue", "state"}),
	}
	m.registry.MustRegister(
		m.requests, m.duration, m.enqueued, m.finished,
		collectors.NewGoCollector(),
		collectors.NewProcessCollector(collectors.ProcessCollectorOpts{}),
	)
	return m
}

func (m *metrics) jobFinished(j job.Job) {
	m.finished.WithLabelValues(j.Queue, string(j.State)).Inc()
}
