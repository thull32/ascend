// Command api is the lesson's boundary end to end: a transport struct parsed
// into a domain type that cannot be invalid, domain errors, and one writeError
// that maps every error to an RFC 9457 problem body, logging only the 5xx
// ones, once, with the request id. main sends five requests and prints the
// responses and the log.
package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/mail"
	"os"
	"strconv"
	"strings"
	"time"
)

// ---- domain: knows nothing about HTTP ----

var (
	ErrNotFound   = errors.New("not found")
	ErrEmailTaken = errors.New("email already registered")
)

// ValidationError lists what is wrong with each field of an input.
type ValidationError struct {
	Fields map[string]string
}

func (e *ValidationError) Error() string { return fmt.Sprintf("invalid input: %v", e.Fields) }

// BusyError means the same request can succeed later, unchanged.
type BusyError struct {
	RetryAfter time.Duration
}

func (e *BusyError) Error() string { return "busy, retry after " + e.RetryAfter.String() }

// User can only be built by NewUser, so every User is valid.
type User struct {
	name  string
	email string
	age   int
}

// NewUser parses raw input into a User, or reports every problem at once.
func NewUser(name, email string, age int) (User, error) {
	fields := map[string]string{}
	name = strings.TrimSpace(name)
	if name == "" || len(name) > 100 {
		fields["name"] = "must be 1 to 100 characters"
	}
	addr, err := mail.ParseAddress(email)
	if err != nil || addr.Name != "" {
		fields["email"] = "must be an email address"
	}
	if age < 13 || age > 150 {
		fields["age"] = "must be between 13 and 150"
	}
	if len(fields) > 0 {
		return User{}, &ValidationError{Fields: fields}
	}
	return User{name: name, email: strings.ToLower(addr.Address), age: age}, nil
}

// ---- transport: the shape of the request body ----

type createUserRequest struct {
	Name  string `json:"name"`
	Email string `json:"email"`
	Age   int    `json:"age"`
}

type userResponse struct {
	Name  string `json:"name"`
	Email string `json:"email"`
}

// ---- the boundary ----

// Problem is an RFC 9457 problem details body, plus two extension members:
// a stable code clients can branch on, and per-field messages.
type Problem struct {
	Type   string            `json:"type"`
	Title  string            `json:"title"`
	Status int               `json:"status"`
	Detail string            `json:"detail,omitempty"`
	Code   string            `json:"code"`
	Errors map[string]string `json:"errors,omitempty"`
}

// writeError is the only place an error becomes a response.
func writeError(w http.ResponseWriter, r *http.Request, err error) {
	var p Problem
	var bad *BadRequest
	var invalid *ValidationError
	var busy *BusyError
	switch {
	case errors.As(err, &bad):
		p.Status, p.Code, p.Detail = bad.Status, "bad_request", bad.Msg
	case errors.As(err, &invalid):
		p.Status, p.Code, p.Errors = http.StatusUnprocessableEntity, "invalid", invalid.Fields
	case errors.Is(err, ErrNotFound):
		p.Status, p.Code = http.StatusNotFound, "not_found"
	case errors.Is(err, ErrEmailTaken):
		p.Status, p.Code, p.Detail = http.StatusConflict, "email_taken", "that email is already registered"
	case errors.As(err, &busy):
		p.Status, p.Code = http.StatusServiceUnavailable, "busy"
		w.Header().Set("Retry-After", strconv.Itoa(max(1, int(busy.RetryAfter.Seconds()))))
	default:
		// Ours to fix: log the whole chain once, send a fixed message.
		p.Status, p.Code = http.StatusInternalServerError, "internal"
		slog.ErrorContext(r.Context(), "request failed",
			"id", r.Header.Get("X-Request-Id"), "method", r.Method, "path", r.URL.Path, "err", err)
	}
	p.Type = "https://api.example.com/problems/" + p.Code
	p.Title = http.StatusText(p.Status)
	writeJSON(w, p.Status, "application/problem+json", p)
}

// writeJSON encodes before writing anything, so an encoding failure can
// still become a 500 instead of half a body.
func writeJSON(w http.ResponseWriter, status int, contentType string, v any) {
	var buf bytes.Buffer
	if err := json.NewEncoder(&buf).Encode(v); err != nil {
		http.Error(w, `{"code":"internal"}`, http.StatusInternalServerError)
		return
	}
	w.Header().Set("Content-Type", contentType)
	w.WriteHeader(status)
	w.Write(buf.Bytes())
}

// BadRequest is a client error with a status and a message safe to send back.
type BadRequest struct {
	Status int
	Msg    string
}

func (e *BadRequest) Error() string { return e.Msg }

// decode is a short version of the decoder in decode.go, whose decodeError
// turns each decoding failure into its own BadRequest.
func decode(w http.ResponseWriter, r *http.Request, dst any) error {
	dec := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<20))
	dec.DisallowUnknownFields()
	if dec.Decode(dst) != nil || dec.Decode(&struct{}{}) != io.EOF {
		return &BadRequest{http.StatusBadRequest, "body must be one JSON object with the documented fields"}
	}
	return nil
}

// apiFunc is the error-returning handler adapter from the net/http lesson.
type apiFunc func(w http.ResponseWriter, r *http.Request) error

func (f apiFunc) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if err := f(w, r); err != nil {
		writeError(w, r, err)
	}
}

type Users interface {
	Create(User) error
}

func createUser(users Users) apiFunc {
	return func(w http.ResponseWriter, r *http.Request) error {
		var req createUserRequest
		if err := decode(w, r, &req); err != nil {
			return err
		}
		u, err := NewUser(req.Name, req.Email, req.Age)
		if err != nil {
			return err
		}
		if err := users.Create(u); err != nil {
			return fmt.Errorf("creating user: %w", err)
		}
		writeJSON(w, http.StatusCreated, "application/json", userResponse{u.name, u.email})
		return nil
	}
}

// fakeUsers fails in whichever way the test asks.
type fakeUsers struct{ err error }

func (f fakeUsers) Create(User) error { return f.err }

func main() {
	slog.SetDefault(slog.New(slog.NewTextHandler(os.Stdout, &slog.HandlerOptions{
		ReplaceAttr: func(_ []string, a slog.Attr) slog.Attr {
			if a.Key == slog.TimeKey {
				return slog.Attr{}
			}
			return a
		},
	})))
	dbDown := fmt.Errorf("insert user: %w", errors.New("dial tcp 10.0.4.7:5432: connect: connection refused"))
	for _, c := range []struct {
		body string
		err  error
	}{
		{`{"name": "Ada", "email": "ADA@example.com", "age": 36}`, nil},
		{`{"name": "Ada", "age": "36"}`, nil},
		{`{"name": "", "email": "ada at example", "age": 7}`, nil},
		{`{"name": "Ada", "email": "ada@example.com", "age": 36}`, ErrEmailTaken},
		{`{"name": "Ada", "email": "ada@example.com", "age": 36}`, &BusyError{RetryAfter: 2 * time.Second}},
		{`{"name": "Ada", "email": "ada@example.com", "age": 36}`, dbDown},
	} {
		req := httptest.NewRequest("POST", "/users", strings.NewReader(c.body))
		req.Header.Set("X-Request-Id", "req-7")
		rec := httptest.NewRecorder()
		createUser(fakeUsers{c.err}).ServeHTTP(rec, req)
		retry := ""
		if ra := rec.Header().Get("Retry-After"); ra != "" {
			retry = " Retry-After: " + ra
		}
		fmt.Printf("%d %s%s\n  %s", rec.Code, rec.Header().Get("Content-Type"), retry, rec.Body.String())
	}
}
