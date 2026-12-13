package exercise

import (
	"io"
	"net/http"
	"time"
)

// Recorder receives one observation per request. In production it is a
// Prometheus histogram with route and code labels.
type Recorder interface {
	Observe(route string, code int, d time.Duration)
}

// NewMux returns the orders API's routes.
func NewMux() *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("POST /orders", func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusCreated)
	})
	mux.HandleFunc("GET /orders/{id}", func(w http.ResponseWriter, r *http.Request) {
		if r.PathValue("id") == "missing" {
			http.NotFound(w, r)
			return
		}
		io.WriteString(w, r.PathValue("id"))
	})
	mux.HandleFunc("GET /orders/{id}/items/{item}", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, r.PathValue("item"))
	})
	return mux
}

// Instrument records the route pattern, status code and duration of every
// request that next serves. next must be (or reach, with the same
// *http.Request) the ServeMux: the mux sets r.Pattern while it routes, so the
// label is read after next.ServeHTTP returns.
func Instrument(rec Recorder, next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		sw := &statusWriter{ResponseWriter: w, code: http.StatusOK}
		next.ServeHTTP(sw, r)
		route := r.Pattern
		if route == "" {
			route = "unmatched" // 404, 405 and redirects: never the raw path
		}
		rec.Observe(route, sw.code, time.Since(start))
	})
}

// statusWriter remembers the status code the handler wrote.
type statusWriter struct {
	http.ResponseWriter
	code int
}

func (w *statusWriter) WriteHeader(code int) {
	w.code = code
	w.ResponseWriter.WriteHeader(code)
}
