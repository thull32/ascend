// Command middleware builds request-id, logging, recovery and deadline
// middleware as func(http.Handler) http.Handler, chains them in the order a
// service needs, and then in the wrong order, printing the log lines each
// chain writes for the same four requests.
package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"time"
	"uuid"
)

// ctxKey is unexported, so no other package can build a key equal to ours.
type ctxKey int

const requestIDKey ctxKey = 0

// RequestIDFrom returns the request id stored by WithRequestID, or "".
func RequestIDFrom(ctx context.Context) string {
	id, _ := ctx.Value(requestIDKey).(string)
	return id
}

// WithRequestID takes the caller's X-Request-Id or makes one, stores it in the
// request's context, and echoes it on the response.
func WithRequestID(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		id := r.Header.Get("X-Request-Id")
		if id == "" || len(id) > 64 {
			id = uuid.New().String()
		}
		w.Header().Set("X-Request-Id", id)
		ctx := context.WithValue(r.Context(), requestIDKey, id)
		next.ServeHTTP(w, r.WithContext(ctx))
	})
}

// statusRecorder remembers the status and size of the response it passes on.
type statusRecorder struct {
	http.ResponseWriter
	status int
	bytes  int
}

func (r *statusRecorder) WriteHeader(code int) {
	if r.status == 0 {
		r.status = code
	}
	r.ResponseWriter.WriteHeader(code)
}

func (r *statusRecorder) Write(b []byte) (int, error) {
	if r.status == 0 {
		r.status = http.StatusOK // an implicit 200, as net/http sends it
	}
	n, err := r.ResponseWriter.Write(b)
	r.bytes += n
	return n, err
}

// Unwrap lets http.ResponseController reach Flush, Hijack and the deadlines.
func (r *statusRecorder) Unwrap() http.ResponseWriter { return r.ResponseWriter }

// Logging writes one line per request, after the handler has returned.
func Logging(log *slog.Logger) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			start := time.Now()
			rec := &statusRecorder{ResponseWriter: w}
			next.ServeHTTP(rec, r)
			if rec.status == 0 {
				rec.status = http.StatusOK // the handler wrote nothing at all
			}
			log.Info("request",
				"id", RequestIDFrom(r.Context()),
				"method", r.Method,
				"path", r.URL.Path,
				"status", rec.status,
				"bytes", rec.bytes,
				"dur", time.Since(start).Round(time.Millisecond))
		})
	}
}

// Recover turns a panic in a handler into a 500 and one error line.
func Recover(log *slog.Logger) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			defer func() {
				v := recover()
				if v == nil {
					return
				}
				if v == http.ErrAbortHandler {
					panic(v) // net/http's own signal to drop the connection
				}
				log.Error("panic", "id", RequestIDFrom(r.Context()), "value", fmt.Sprint(v))
				http.Error(w, "internal error", http.StatusInternalServerError)
			}()
			next.ServeHTTP(w, r)
		})
	}
}

// Deadline gives every request a budget that handlers and the calls they make
// see through r.Context().
func Deadline(d time.Duration) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			ctx, cancel := context.WithTimeout(r.Context(), d)
			defer cancel()
			next.ServeHTTP(w, r.WithContext(ctx))
		})
	}
}

func routes() *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /ok", func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprintln(w, "ok")
	})
	mux.HandleFunc("GET /boom", func(w http.ResponseWriter, r *http.Request) {
		parts := strings.Split(r.URL.Path, "/")
		fmt.Fprintln(w, parts[5]) // a bug: the path has two parts
	})
	mux.HandleFunc("GET /slow", func(w http.ResponseWriter, r *http.Request) {
		select {
		case <-time.After(5 * time.Second): // stands in for a slow query
			fmt.Fprintln(w, "done")
		case <-r.Context().Done():
			err := context.Cause(r.Context())
			if errors.Is(err, context.DeadlineExceeded) {
				http.Error(w, "timed out", http.StatusServiceUnavailable)
			}
		}
	})
	return mux
}

func send(h http.Handler) {
	for i, path := range []string{"/ok", "/missing", "/boom", "/slow"} {
		req := httptest.NewRequest("GET", path, nil)
		req.Header.Set("X-Request-Id", fmt.Sprintf("req-%d", i+1))
		rec := httptest.NewRecorder()
		func() {
			defer func() {
				if v := recover(); v != nil {
					fmt.Printf("  %s: the panic reached the server: %v\n", path, v)
				}
			}()
			h.ServeHTTP(rec, req)
		}()
	}
}

func main() {
	log := slog.New(slog.NewTextHandler(os.Stdout, &slog.HandlerOptions{
		ReplaceAttr: func(_ []string, a slog.Attr) slog.Attr {
			if a.Key == slog.TimeKey {
				return slog.Attr{} // keep the transcript stable
			}
			return a
		},
	}))
	mux := routes()

	fmt.Println("request id, then logging, then recovery, then the deadline:")
	var h http.Handler = mux
	h = Deadline(100 * time.Millisecond)(h)
	h = Recover(log)(h)
	h = Logging(log)(h)
	h = WithRequestID(h)
	send(h)

	fmt.Println("recovery outside logging, request id inside it:")
	h = mux
	h = Deadline(100 * time.Millisecond)(h)
	h = WithRequestID(h)
	h = Logging(log)(h)
	h = Recover(log)(h)
	send(h)
}
