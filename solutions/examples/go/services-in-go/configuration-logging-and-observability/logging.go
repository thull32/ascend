// Command logging builds a service's logger the way the lesson recommends: a
// JSON handler with a level that can change at run time, wrapped by a handler
// that copies request-scoped IDs from the context onto every record.
package main

import (
	"context"
	"crypto/rand"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"strconv"
)

type requestIDKey struct{}

// contextHandler adds the request ID carried by ctx to every record logged
// with a context. Everything else is the wrapped handler's job.
type contextHandler struct{ slog.Handler }

func (h contextHandler) Handle(ctx context.Context, r slog.Record) error {
	if id, ok := ctx.Value(requestIDKey{}).(string); ok {
		r.AddAttrs(slog.String("request_id", id))
	}
	return h.Handler.Handle(ctx, r)
}

// WithAttrs and WithGroup must re-wrap: the embedded methods would return the
// inner handler, and every logger made with With would lose Handle above.
func (h contextHandler) WithAttrs(attrs []slog.Attr) slog.Handler {
	return contextHandler{h.Handler.WithAttrs(attrs)}
}

func (h contextHandler) WithGroup(name string) slog.Handler {
	return contextHandler{h.Handler.WithGroup(name)}
}

// newLogger is called once, in main. The LevelVar lets an admin endpoint
// change the level of a running process.
func newLogger(w io.Writer, level *slog.LevelVar) *slog.Logger {
	h := slog.NewJSONHandler(w, &slog.HandlerOptions{Level: level})
	return slog.New(contextHandler{h})
}

// withRequestID gives each request an ID, puts it in the context for the
// logger, and returns it to the client so a bug report can quote it.
func withRequestID(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		id := rand.Text()[:12]
		w.Header().Set("X-Request-Id", id)
		next.ServeHTTP(w, r.WithContext(context.WithValue(r.Context(), requestIDKey{}, id)))
	})
}

var errCardDeclined = errors.New("card declined")

type orderHandler struct {
	log *slog.Logger
}

func (h *orderHandler) placeOrder(w http.ResponseWriter, r *http.Request) {
	ctx := r.Context()
	log := h.log.With("order_id", r.PathValue("id"))
	cents, err := strconv.Atoi(r.FormValue("cents"))
	if err != nil {
		http.Error(w, "cents must be a whole number", http.StatusBadRequest)
		return
	}
	log.DebugContext(ctx, "charging", "amount_cents", cents)
	if err := charge(ctx, cents); err != nil {
		// Logged once, here at the boundary, with everything known about it.
		log.ErrorContext(ctx, "place order failed", "err", err, "amount_cents", cents)
		http.Error(w, "payment failed", http.StatusPaymentRequired)
		return
	}
	log.InfoContext(ctx, "order placed", "amount_cents", cents)
}

// charge returns its error with context and does not log it: its caller will.
func charge(ctx context.Context, cents int) error {
	if cents > 5000 {
		return fmt.Errorf("charge %d cents: %w", cents, errCardDeclined)
	}
	return nil
}

// embedOnly is the bug the comment on contextHandler warns about.
type embedOnly struct{ slog.Handler }

func (h embedOnly) Handle(ctx context.Context, r slog.Record) error {
	if id, ok := ctx.Value(requestIDKey{}).(string); ok {
		r.AddAttrs(slog.String("request_id", id))
	}
	return h.Handler.Handle(ctx, r)
}

func main() {
	level := new(slog.LevelVar) // INFO until someone changes it
	logger := newLogger(os.Stdout, level)

	mux := http.NewServeMux()
	h := &orderHandler{log: logger}
	mux.HandleFunc("POST /orders/{id}", h.placeOrder)
	srv := withRequestID(mux)

	srv.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest("POST", "/orders/A-1001?cents=4200", nil))
	level.Set(slog.LevelDebug)
	srv.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest("POST", "/orders/A-1002?cents=9900", nil))

	fmt.Println("--- a wrapper that only overrides Handle:")
	ctx := context.WithValue(context.Background(), requestIDKey{}, "req-1")
	broken := slog.New(embedOnly{slog.NewJSONHandler(os.Stdout, nil)})
	broken.InfoContext(ctx, "direct")
	broken.With("order_id", "A-1003").InfoContext(ctx, "through With")
}
