package api

import (
	"bytes"
	"context"
	"encoding/json"
	jsonv2 "encoding/json/v2"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"mime"
	"net/http"
	"strings"

	"example.com/jobq/internal/job"
)

// maxBody is the largest request body the API reads.
const maxBody = 64 << 10

// An httpError is an error that only the HTTP layer detects, with the status
// and code it is answered with.
type httpError struct {
	status  int
	code    string
	message string
}

func (e *httpError) Error() string { return e.message }

var (
	errNoRoute          = &httpError{http.StatusNotFound, "not_found", "no such route"}
	errMethodNotAllowed = &httpError{http.StatusMethodNotAllowed, "method_not_allowed", "method not allowed on this path; see the Allow header"}
	errUnsupportedType  = &httpError{http.StatusUnsupportedMediaType, "unsupported_media_type", "the body must be application/json"}
	errTooLarge         = &httpError{http.StatusRequestEntityTooLarge, "payload_too_large", "the body must be at most 64 KiB"}
	errShuttingDown     = &httpError{http.StatusServiceUnavailable, "unavailable", "the server is shutting down"}
	errNotReady         = &httpError{http.StatusServiceUnavailable, "unavailable", "the database is not reachable"}
)

// readJSON decodes the request's body into dst, which must be a pointer to a
// struct, and returns the body. Unknown or duplicate members, trailing data
// and anything but a JSON object are errors.
//
// It decodes with encoding/json/v2, whose defaults are the strict ones the
// API wants: member names match case-sensitively, and a name given twice is
// an error rather than last-one-wins.
func readJSON(w http.ResponseWriter, r *http.Request, dst any) ([]byte, error) {
	if mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type")); err != nil || mt != "application/json" {
		return nil, errUnsupportedType
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, maxBody))
	if _, ok := errors.AsType[*http.MaxBytesError](err); ok {
		return nil, errTooLarge
	}
	if err != nil {
		return nil, badBody("could not be read: %v", err)
	}
	// Decoding null or an empty body into a struct is not an error, so
	// insist on an object first.
	if !bytes.HasPrefix(bytes.TrimLeft(body, " \t\r\n"), []byte("{")) {
		return nil, badBody("must be a JSON object")
	}
	if err := jsonv2.Unmarshal(body, dst, jsonv2.RejectUnknownMembers(true)); err != nil {
		return nil, badBody("%s", strings.TrimPrefix(err.Error(), "json: "))
	}
	return body, nil
}

func badBody(format string, args ...any) error {
	return &job.ValidationError{Field: "body", Reason: fmt.Sprintf(format, args...)}
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	// An error here means the client has gone: there is no one to tell.
	_ = json.NewEncoder(w).Encode(v)
}

// writeError answers a request with err in the API's error format, logging
// it if it is the server's fault. It is the one place where errors become
// statuses.
func (s *Server) writeError(w http.ResponseWriter, r *http.Request, err error) {
	status, code, message := http.StatusInternalServerError, "internal", "internal error"
	switch {
	case errors.Is(err, job.ErrNotFound):
		status, code, message = http.StatusNotFound, "not_found", err.Error()
	case errors.Is(err, job.ErrNotCancellable):
		status, code, message = http.StatusConflict, "not_cancellable", err.Error()
	case errors.Is(err, job.ErrLeaseLost):
		status, code, message = http.StatusConflict, "lease_lost", err.Error()
	case errors.Is(err, job.ErrIdempotencyConflict):
		status, code, message = http.StatusConflict, "idempotency_conflict", err.Error()
	case errors.Is(err, context.DeadlineExceeded):
		status, code, message = http.StatusServiceUnavailable, "unavailable", "the database did not answer in time; retry later"
	default:
		if verr, ok := errors.AsType[*job.ValidationError](err); ok {
			status, code, message = http.StatusBadRequest, "invalid_request", verr.Error()
		} else if herr, ok := errors.AsType[*httpError](err); ok {
			status, code, message = herr.status, herr.code, herr.message
		}
	}
	if status >= 500 {
		// The client gets a fixed message; the detail is for operators.
		s.logger.LogAttrs(r.Context(), slog.LevelError, "request failed",
			slog.Int("status", status), slog.String("error", err.Error()))
	}
	type body struct {
		Code    string `json:"code"`
		Message string `json:"message"`
	}
	writeJSON(w, status, struct {
		Error body `json:"error"`
	}{body{code, message}})
}
