package exercise

import (
	"context"
	"fmt"
	"net/http"
)

// NewReportHandler serves the report named by the id query parameter,
// built by build, which calls a slow downstream service. At most limit
// requests may be building a report at once.
func NewReportHandler(limit int, build func(ctx context.Context, id string) (string, error)) http.Handler {
	// One token per request allowed in progress; a full channel means
	// the downstream already has all the work it can take.
	inProgress := make(chan struct{}, limit)
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		select {
		case inProgress <- struct{}{}:
			defer func() { <-inProgress }() // released however the request ends
		default:
			// Full: answer now rather than queue. Waiting would only add
			// latency and memory, and the client may retry elsewhere.
			w.Header().Set("Retry-After", "1")
			http.Error(w, "too busy, retry shortly", http.StatusServiceUnavailable)
			return
		}
		report, err := build(r.Context(), r.URL.Query().Get("id"))
		if err != nil {
			http.Error(w, "report failed", http.StatusBadGateway)
			return
		}
		fmt.Fprint(w, report)
	})
}
