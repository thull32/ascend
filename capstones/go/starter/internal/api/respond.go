package api

import (
	"net/http"
)

// maxBody is the largest request body the API reads.
const maxBody = 64 << 10

// An httpError is an error that only the HTTP layer detects (an unknown
// route, a body too large...), with the status and code it is answered with.
type httpError struct {
	status  int
	code    string
	message string
}

func (e *httpError) Error() string { return e.message }

// readJSON decodes the request's body into dst, which must be a pointer to a
// struct, and returns the body. It checks in SPEC.md's order: the media type
// (415), the size (413), then the JSON (400). Unknown or duplicate members,
// trailing data and anything but a JSON object are errors.
func readJSON(w http.ResponseWriter, r *http.Request, dst any) ([]byte, error) {
	panic("TODO(milestone 2): http.MaxBytesReader, then encoding/json/v2's strict defaults")
}

// writeJSON writes v as the response's JSON body with the given status.
func writeJSON(w http.ResponseWriter, status int, v any) {
	panic("TODO(milestone 2)")
}

// writeError answers a request with err in the API's error format, logging
// it if it is the server's fault. It is the one place where errors become
// statuses, and a 5xx's message never contains err's text.
func (s *Server) writeError(w http.ResponseWriter, r *http.Request, err error) {
	panic("TODO(milestone 2): errors.Is for job's sentinels, errors.AsType for *job.ValidationError and *httpError")
}
