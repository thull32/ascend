// Command metrics records request durations by route pattern, and compares
// the series it creates with a counter labelled by raw path, for the same
// traffic: a thousand orders and a scanner probing paths that do not exist.
package main

import (
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"strconv"
	"time"

	"github.com/prometheus/client_golang/prometheus"
	"github.com/prometheus/client_golang/prometheus/collectors"
	"github.com/prometheus/client_golang/prometheus/promhttp"
)

// httpMetrics holds the service's HTTP instruments. It is built in main and
// registered on a registry main owns, not on the global default.
type httpMetrics struct {
	duration *prometheus.HistogramVec
}

func newHTTPMetrics(reg prometheus.Registerer) *httpMetrics {
	m := &httpMetrics{
		duration: prometheus.NewHistogramVec(prometheus.HistogramOpts{
			Name:    "http_server_request_duration_seconds",
			Help:    "Time from request received to handler returned, by route pattern and status code.",
			Buckets: []float64{.005, .01, .025, .05, .1, .25, .5, 1, 2.5, 5},
		}, []string{"route", "code"}),
	}
	reg.MustRegister(m.duration)
	return m
}

// instrument wraps the whole mux. The mux sets r.Pattern while it routes,
// so the label is read after next.ServeHTTP returns, never before.
func (m *httpMetrics) instrument(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		sw := &statusWriter{ResponseWriter: w, code: http.StatusOK}
		next.ServeHTTP(sw, r)
		route := r.Pattern // "GET /orders/{id}"; Go 1.23+
		if route == "" {
			route = "unmatched" // 404s and redirects: never the raw path
		}
		m.duration.WithLabelValues(route, strconv.Itoa(sw.code)).Observe(time.Since(start).Seconds())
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

// Unwrap lets http.ResponseController reach Flush and deadlines underneath.
func (w *statusWriter) Unwrap() http.ResponseWriter { return w.ResponseWriter }

// byPath is the habit, for comparison: a counter labelled with the raw path.
func byPath(c *prometheus.CounterVec, next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		c.WithLabelValues(r.URL.Path).Inc()
		next.ServeHTTP(w, r)
	})
}

func routes() *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /orders/{id}", func(w http.ResponseWriter, r *http.Request) {
		io.WriteString(w, r.PathValue("id"))
	})
	mux.HandleFunc("POST /orders", func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusCreated)
	})
	return mux
}

// series counts the time series a registry currently exposes, and the size
// of one scrape of it.
func series(reg *prometheus.Registry) (int, int) {
	families, err := reg.Gather()
	if err != nil {
		panic(err)
	}
	n := 0
	for _, f := range families {
		for _, m := range f.GetMetric() {
			if h := m.GetHistogram(); h != nil {
				n += len(h.GetBucket()) + 3 // buckets, +Inf, _sum, _count
			} else {
				n++
			}
		}
	}
	rec := httptest.NewRecorder()
	promhttp.HandlerFor(reg, promhttp.HandlerOpts{}).ServeHTTP(rec, httptest.NewRequest("GET", "/metrics", nil))
	return n, rec.Body.Len()
}

func main() {
	good := prometheus.NewRegistry()
	byPattern := newHTTPMetrics(good).instrument(routes())

	bad := prometheus.NewRegistry()
	requests := prometheus.NewCounterVec(prometheus.CounterOpts{Name: "requests"}, []string{"path"})
	bad.MustRegister(requests)
	byRawPath := byPath(requests, routes())

	for i := range 1000 {
		for _, h := range []http.Handler{byPattern, byRawPath} {
			h.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest("GET", "/orders/A-"+strconv.Itoa(i), nil))
			h.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest("GET", "/wp-admin/"+strconv.Itoa(i)+".php", nil))
		}
	}
	n, size := series(good)
	fmt.Printf("route pattern: %5d series, %7d bytes per scrape\n", n, size)
	n, size = series(bad)
	fmt.Printf("raw path:      %5d series, %7d bytes per scrape\n", n, size)

	// What a scrape of the good registry adds when the runtime is included.
	good.MustRegister(collectors.NewGoCollector(), collectors.NewProcessCollector(collectors.ProcessCollectorOpts{}))
	n, size = series(good)
	fmt.Printf("with Go and process collectors: %d series, %d bytes per scrape\n", n, size)
}
