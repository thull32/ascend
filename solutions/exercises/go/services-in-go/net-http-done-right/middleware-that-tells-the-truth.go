package exercise

import (
	"context"
	"net/http"
	"strconv"
	"sync/atomic"
)

// Entry is one access-log line.
type Entry struct {
	RequestID string
	Method    string
	Path      string
	Status    int
}

var lastID atomic.Int64

// ctxKey is unexported, so no other package can build a key equal to ours.
type ctxKey struct{}

// WithRequestID stores the caller's X-Request-Id, or a new id, in the
// request's context, and echoes it on the response.
func WithRequestID(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		id := r.Header.Get("X-Request-Id")
		if id == "" {
			id = "gen-" + strconv.FormatInt(lastID.Add(1), 10)
		}
		w.Header().Set("X-Request-Id", id)
		ctx := context.WithValue(r.Context(), ctxKey{}, id)
		next.ServeHTTP(w, r.WithContext(ctx))
	})
}

// RequestID returns the id WithRequestID stored in r's context, or "".
func RequestID(r *http.Request) string {
	id, _ := r.Context().Value(ctxKey{}).(string)
	return id
}

type statusRecorder struct {
	http.ResponseWriter
	status int
}

func (r *statusRecorder) WriteHeader(code int) {
	if r.status == 0 {
		r.status = code
	}
	r.ResponseWriter.WriteHeader(code)
}

func (r *statusRecorder) Write(b []byte) (int, error) {
	if r.status == 0 {
		r.status = http.StatusOK
	}
	return r.ResponseWriter.Write(b)
}

// Unwrap lets http.ResponseController reach the writer underneath.
func (r *statusRecorder) Unwrap() http.ResponseWriter { return r.ResponseWriter }

// Logging calls log once per request, after the handler has returned, with
// the status the client received.
func Logging(log func(Entry)) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			rec := &statusRecorder{ResponseWriter: w}
			next.ServeHTTP(rec, r)
			if rec.status == 0 {
				rec.status = http.StatusOK
			}
			log(Entry{RequestID(r), r.Method, r.URL.Path, rec.status})
		})
	}
}

// Recover turns a panic in a handler into a 500.
func Recover(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		defer func() {
			if v := recover(); v != nil {
				http.Error(w, "internal error", http.StatusInternalServerError)
			}
		}()
		next.ServeHTTP(w, r)
	})
}

// Chain wraps h in the service's middleware. The request id is outermost so
// every log line has it; Recover sits inside Logging so the log sees its 500.
func Chain(h http.Handler, log func(Entry)) http.Handler {
	return WithRequestID(Logging(log)(Recover(h)))
}
