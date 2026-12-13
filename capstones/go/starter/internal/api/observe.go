package api

import (
	"context"
	"log/slog"
	"net/http"
)

// observe gives every request an id (SPEC.md, "Request ids"), then records
// its outcome in the access log and, from milestone 5, the metrics.
func (s *Server) observe(next http.Handler) http.Handler {
	panic("TODO(milestone 2): the request id; milestone 5: the access log and metrics")
}

// routeLabel turns the mux pattern that matched a request (r.Pattern, such as
// "GET /v1/jobs/{id}") into the route label of its metrics ("/v1/jobs/{id}",
// or "unmatched").
func routeLabel(pattern string) string {
	panic("TODO(milestone 5)")
}

// requestIDHandler adds the id of the request being served, if any, to every
// log record written with that request's context. It wraps the handler of the
// logger the Server is given.
type requestIDHandler struct {
	slog.Handler
}

func (h requestIDHandler) Handle(ctx context.Context, rec slog.Record) error {
	panic("TODO(milestone 5)")
}

func (h requestIDHandler) WithAttrs(attrs []slog.Attr) slog.Handler {
	panic("TODO(milestone 5)")
}

func (h requestIDHandler) WithGroup(name string) slog.Handler {
	panic("TODO(milestone 5)")
}
