package api

import (
	"context"
	"fmt"
	"log/slog"
	"net/http"
	"regexp"
	"runtime/debug"
	"strconv"
	"strings"
	"time"
	"uuid"
)

// observe gives every request an id, then records its outcome in the metrics
// and the access log, even when the handler panics (see serve).
func (s *Server) observe(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		id := r.Header.Get("X-Request-Id")
		if !requestIDPattern.MatchString(id) {
			id = uuid.New().String()
		}
		w.Header().Set("X-Request-Id", id)
		r = r.WithContext(context.WithValue(r.Context(), requestIDKey{}, id))
		rec := &statusRecorder{ResponseWriter: w, status: http.StatusOK}

		aborted := s.serve(next, rec, r)

		route := routeLabel(r.Pattern) // set by the mux as it routed r
		elapsed := time.Since(start)
		s.metrics.requests.WithLabelValues(r.Method, route, strconv.Itoa(rec.status)).Inc()
		s.metrics.duration.WithLabelValues(r.Method, route).Observe(elapsed.Seconds())
		s.logger.LogAttrs(r.Context(), slog.LevelInfo, "request",
			slog.String("method", r.Method),
			slog.String("path", r.URL.Path),
			slog.String("route", route),
			slog.Int("status", rec.status),
			// Milliseconds as a number, rather than slog's integer
			// nanoseconds for a Duration: what a person or a query reads.
			slog.Float64("duration_ms", float64(elapsed)/float64(time.Millisecond)),
		)
		if aborted {
			// The response is half sent: drop the connection, as net/http
			// does for a panic, without its log line (ours is written).
			panic(http.ErrAbortHandler)
		}
	})
}

// serve runs next, and turns a panic in it into a failure like any other:
// a 500 with the API's fixed message, logged once at level error with the
// panic's value and stack under the request's id. net/http would recover the
// panic too, but only to drop the connection with a line on its own logger:
// no response, no access log, no metric.
//
// If the handler had already started its response, no 500 can be sent:
// serve reports aborted, and observe drops the connection once it has
// recorded the request. A handler that panics with http.ErrAbortHandler asks
// for exactly that drop, silently, so that panic is passed on untouched.
func (s *Server) serve(next http.Handler, w *statusRecorder, r *http.Request) (aborted bool) {
	defer func() {
		v := recover()
		if v == nil {
			return
		}
		if v == http.ErrAbortHandler {
			panic(v)
		}
		err := fmt.Errorf("handler panicked: %v\n%s", v, debug.Stack())
		if !w.started {
			s.writeError(w, r, err) // logs it, as it logs every 5xx
			return
		}
		s.logger.LogAttrs(r.Context(), slog.LevelError, "request failed",
			slog.Int("status", w.status), slog.String("error", err.Error()))
		aborted = true
	}()
	next.ServeHTTP(w, r)
	return false
}

// routeLabel turns the mux pattern that matched a request into the route
// template for its metrics: "GET /v1/jobs/{id}" becomes "/v1/jobs/{id}". The
// path, which holds ids and queue names, would make a series per job.
func routeLabel(pattern string) string {
	if _, path, ok := strings.Cut(pattern, " "); ok {
		pattern = path
	}
	if pattern == "/" { // the catch-all for unknown paths
		return "unmatched"
	}
	return pattern
}

// statusRecorder remembers the status a handler wrote, and whether it has
// started its response.
type statusRecorder struct {
	http.ResponseWriter
	status  int
	started bool
}

func (r *statusRecorder) WriteHeader(status int) {
	r.status, r.started = status, true
	r.ResponseWriter.WriteHeader(status)
}

func (r *statusRecorder) Write(b []byte) (int, error) {
	r.started = true // a Write without WriteHeader sends 200
	return r.ResponseWriter.Write(b)
}

// Unwrap lets http.ResponseController reach the connection's own writer.
func (r *statusRecorder) Unwrap() http.ResponseWriter {
	return r.ResponseWriter
}

// requestIDPattern is what a client's X-Request-Id must look like for the
// server to adopt it; anything else could forge or garble log lines.
var requestIDPattern = regexp.MustCompile(`^[A-Za-z0-9._-]{1,128}$`)

type requestIDKey struct{}

// requestIDHandler adds the id of the request being served, if any, to every
// log record written with that request's context.
type requestIDHandler struct {
	slog.Handler
}

func (h requestIDHandler) Handle(ctx context.Context, rec slog.Record) error {
	if id, ok := ctx.Value(requestIDKey{}).(string); ok {
		rec.AddAttrs(slog.String("request_id", id))
	}
	return h.Handler.Handle(ctx, rec)
}

func (h requestIDHandler) WithAttrs(attrs []slog.Attr) slog.Handler {
	return requestIDHandler{h.Handler.WithAttrs(attrs)}
}

func (h requestIDHandler) WithGroup(name string) slog.Handler {
	return requestIDHandler{h.Handler.WithGroup(name)}
}
