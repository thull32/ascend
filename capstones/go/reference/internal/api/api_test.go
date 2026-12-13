package api_test

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
	"uuid"

	"github.com/google/go-cmp/cmp"

	"example.com/jobq/internal/api"
	"example.com/jobq/internal/job"
	"example.com/jobq/internal/memstore"
)

// newServer returns an API over an empty in-memory store, and the buffer its
// logs go to.
func newServer(t *testing.T) (*api.Server, *bytes.Buffer) {
	t.Helper()
	return newServerOn(t, memstore.New(10*time.Millisecond))
}

func newServerOn(t *testing.T, store api.Store) (*api.Server, *bytes.Buffer) {
	t.Helper()
	var logs bytes.Buffer
	return api.New(store, slog.New(slog.NewJSONHandler(&logs, nil))), &logs
}

// do serves one request and returns the response and its decoded body.
func do(t *testing.T, h http.Handler, method, path, body string, header ...string) (*http.Response, map[string]any) {
	t.Helper()
	r := httptest.NewRequest(method, path, strings.NewReader(body))
	if body != "" {
		r.Header.Set("Content-Type", "application/json")
	}
	for i := 0; i+1 < len(header); i += 2 {
		r.Header.Set(header[i], header[i+1])
	}
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	resp := w.Result()
	var decoded map[string]any
	if strings.HasPrefix(resp.Header.Get("Content-Type"), "application/json") {
		if err := json.NewDecoder(resp.Body).Decode(&decoded); err != nil {
			t.Fatalf("%s %s: decoding the response: %v", method, path, err)
		}
	}
	return resp, decoded
}

func errorCode(body map[string]any) string {
	e, _ := body["error"].(map[string]any)
	code, _ := e["code"].(string)
	return code
}

func TestRequestErrors(t *testing.T) {
	srv, _ := newServer(t)
	_, queued := do(t, srv, "POST", "/v1/queues/q/jobs", `{"payload":{}}`)
	id := queued["id"].(string)

	tests := []struct {
		name         string
		method, path string
		body         string
		header       []string
		wantStatus   int
		wantCode     string
	}{
		{name: "unknown route", method: "GET", path: "/v1/nope", wantStatus: 404, wantCode: "not_found"},
		{name: "wrong method", method: "PUT", path: "/v1/jobs/" + id, wantStatus: 405, wantCode: "method_not_allowed"},
		{name: "unknown job", method: "GET", path: "/v1/jobs/" + uuid.New().String(), wantStatus: 404, wantCode: "not_found"},
		{name: "malformed id", method: "GET", path: "/v1/jobs/42", wantStatus: 404, wantCode: "not_found"},
		{name: "bad queue", method: "GET", path: "/v1/queues/Q/stats", wantStatus: 400, wantCode: "invalid_request"},
		{name: "not JSON", method: "POST", path: "/v1/queues/q/jobs", body: `{"payload":`, wantStatus: 400, wantCode: "invalid_request"},
		{name: "unknown member", method: "POST", path: "/v1/queues/q/jobs", body: `{"payload":{},"x":1}`, wantStatus: 400, wantCode: "invalid_request"},
		{name: "duplicate member", method: "POST", path: "/v1/queues/q/jobs", body: `{"payload":{},"payload":{}}`, wantStatus: 400, wantCode: "invalid_request"},
		{name: "member in another case", method: "POST", path: "/v1/queues/q/jobs", body: `{"Payload":{}}`, wantStatus: 400, wantCode: "invalid_request"},
		{name: "trailing data", method: "POST", path: "/v1/queues/q/jobs", body: `{"payload":{}} 1`, wantStatus: 400, wantCode: "invalid_request"},
		{name: "null body", method: "POST", path: "/v1/queues/q/jobs", body: `null`, wantStatus: 400, wantCode: "invalid_request"},
		{name: "fraction", method: "POST", path: "/v1/queues/q/jobs", body: `{"payload":{},"priority":1.5}`, wantStatus: 400, wantCode: "invalid_request"},
		{name: "too large", method: "POST", path: "/v1/queues/q/jobs", body: `{"payload":{"x":"` + strings.Repeat("x", 64<<10) + `"}}`, wantStatus: 413, wantCode: "payload_too_large"},
		{name: "cancel", method: "DELETE", path: "/v1/jobs/" + id, wantStatus: 200},
		{name: "cancelled twice", method: "DELETE", path: "/v1/jobs/" + id, wantStatus: 409, wantCode: "not_cancellable"},
		{name: "lease lost", method: "POST", path: "/v1/jobs/" + id + "/complete", body: `{"worker":"w"}`, wantStatus: 409, wantCode: "lease_lost"},
		{name: "missing worker", method: "POST", path: "/v1/jobs/" + id + "/heartbeat", body: `{"lease_seconds":5}`, wantStatus: 400, wantCode: "invalid_request"},
		{name: "bad key", method: "POST", path: "/v1/queues/q/jobs", body: `{"payload":{}}`, header: []string{"Idempotency-Key", "a b"}, wantStatus: 400, wantCode: "invalid_request"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			resp, body := do(t, srv, tt.method, tt.path, tt.body, tt.header...)
			if resp.StatusCode != tt.wantStatus || errorCode(body) != tt.wantCode {
				t.Errorf("%s %s = %d %q, want %d %q (body %v)", tt.method, tt.path,
					resp.StatusCode, errorCode(body), tt.wantStatus, tt.wantCode, body)
			}
		})
	}
}

func TestUnsupportedMediaType(t *testing.T) {
	srv, _ := newServer(t)
	r := httptest.NewRequest("POST", "/v1/queues/q/jobs", strings.NewReader(`{"payload":{}}`))
	r.Header.Set("Content-Type", "text/plain")
	w := httptest.NewRecorder()
	srv.ServeHTTP(w, r)
	if w.Code != http.StatusUnsupportedMediaType {
		t.Errorf("POST with Content-Type text/plain = %d, want %d", w.Code, http.StatusUnsupportedMediaType)
	}
}

// brokenStore is a Store whose every method fails with err. Embedding the
// interface supplies the methods; calling one not overridden would panic.
type brokenStore struct {
	api.Store
	err error
}

func (s brokenStore) Get(context.Context, uuid.UUID) (job.Job, error) { return job.Job{}, s.err }
func (s brokenStore) Ping(context.Context) error                      { return s.err }

func TestStoreFailures(t *testing.T) {
	secret := "dial tcp 10.0.0.7:5432: connection refused"
	tests := []struct {
		name       string
		err        error
		wantStatus int
		wantCode   string
	}{
		{name: "timeout", err: fmt.Errorf("reading job: %w", context.DeadlineExceeded), wantStatus: 503, wantCode: "unavailable"},
		{name: "anything else", err: errors.New(secret), wantStatus: 500, wantCode: "internal"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			srv, logs := newServerOn(t, brokenStore{err: tt.err})
			resp, body := do(t, srv, "GET", "/v1/jobs/"+uuid.New().String(), "", "X-Request-Id", "req-1")
			if resp.StatusCode != tt.wantStatus || errorCode(body) != tt.wantCode {
				t.Fatalf("GET = %d %q, want %d %q", resp.StatusCode, errorCode(body), tt.wantStatus, tt.wantCode)
			}
			if msg := fmt.Sprint(body); strings.Contains(msg, tt.err.Error()) {
				t.Errorf("response %v leaks the internal error", msg)
			}
			if !strings.Contains(logs.String(), tt.err.Error()) || !strings.Contains(logs.String(), `"request_id":"req-1"`) {
				t.Errorf("logs do not record the error under the request id:\n%s", logs)
			}
		})
	}
}

// panickingStore is a Store whose Get panics with value.
type panickingStore struct {
	api.Store
	value any
}

func (s panickingStore) Get(context.Context, uuid.UUID) (job.Job, error) { panic(s.value) }

func TestHandlerPanic(t *testing.T) {
	const secret = "dial tcp 10.0.0.7:5432: an invariant broke"
	srv, logs := newServerOn(t, panickingStore{value: secret})
	resp, body := do(t, srv, "GET", "/v1/jobs/"+uuid.New().String(), "", "X-Request-Id", "req-panic")

	if resp.StatusCode != http.StatusInternalServerError || errorCode(body) != "internal" {
		t.Fatalf("GET with a panicking handler = %d %v, want 500 internal", resp.StatusCode, body)
	}
	if msg := fmt.Sprint(body); strings.Contains(msg, secret) {
		t.Errorf("response %v leaks the panic value", msg)
	}
	if got := resp.Header.Get("X-Request-Id"); got != "req-panic" {
		t.Errorf("X-Request-Id = %q, want req-panic", got)
	}

	var errorLines, access int
	for line := range strings.Lines(logs.String()) {
		var rec map[string]any
		if err := json.Unmarshal([]byte(line), &rec); err != nil {
			t.Fatalf("log line %q is not JSON: %v", line, err)
		}
		if rec["request_id"] != "req-panic" {
			t.Errorf("log line without the request id: %s", line)
		}
		switch {
		case rec["level"] == "ERROR":
			errorLines++
			if e, _ := rec["error"].(string); !strings.Contains(e, secret) || !strings.Contains(e, "goroutine") {
				t.Errorf("the error line lacks the panic value or the stack: %s", line)
			}
		case rec["msg"] == "request":
			access++
			if _, ok := rec["duration_ms"].(float64); !ok || rec["status"] != float64(500) {
				t.Errorf("access log line = %s, want status 500 and a duration_ms", line)
			}
		}
	}
	if errorLines != 1 || access != 1 {
		t.Errorf("logged %d error lines and %d access lines, want 1 of each:\n%s", errorLines, access, logs)
	}

	metrics, _ := do(t, srv, "GET", "/metrics", "")
	text, err := io.ReadAll(metrics.Body)
	if err != nil {
		t.Fatal(err)
	}
	if want := `jobq_http_requests_total{method="GET",route="/v1/jobs/{id}",status="500"} 1`; !bytes.Contains(text, []byte(want)) {
		t.Errorf("/metrics lacks %s", want)
	}
}

func TestHandlerPanicWithErrAbortHandler(t *testing.T) {
	srv, logs := newServerOn(t, panickingStore{value: http.ErrAbortHandler})
	defer func() {
		if v := recover(); v != http.ErrAbortHandler {
			t.Errorf("recovered %v, want http.ErrAbortHandler passed on to net/http", v)
		}
		if strings.Contains(logs.String(), `"level":"ERROR"`) {
			t.Errorf("an abort the handler asked for is logged as an error:\n%s", logs)
		}
	}()
	do(t, srv, "GET", "/v1/jobs/"+uuid.New().String(), "")
	t.Error("the request returned, want the http.ErrAbortHandler panic passed on")
}

func TestReadyz(t *testing.T) {
	tests := []struct {
		name       string
		store      api.Store
		draining   bool
		wantStatus int
	}{
		{name: "ready", store: memstore.New(time.Second), wantStatus: 200},
		{name: "database down", store: brokenStore{err: errors.New("down")}, wantStatus: 503},
		{name: "shutting down", store: memstore.New(time.Second), draining: true, wantStatus: 503},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			srv, _ := newServerOn(t, tt.store)
			if tt.draining {
				srv.BeginShutdown()
			}
			if resp, body := do(t, srv, "GET", "/readyz", ""); resp.StatusCode != tt.wantStatus {
				t.Errorf("GET /readyz = %d %v, want %d", resp.StatusCode, body, tt.wantStatus)
			}
		})
	}
}

func TestRequestID(t *testing.T) {
	tests := []struct {
		name, sent string
		wantEcho   bool
	}{
		{name: "sane id is echoed", sent: "abc-123.x_y", wantEcho: true},
		{name: "none sent", sent: ""},
		{name: "insane id is replaced", sent: "a b"},
		{name: "too long", sent: strings.Repeat("a", 129)},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			srv, logs := newServer(t)
			resp, _ := do(t, srv, "GET", "/healthz", "", "X-Request-Id", tt.sent)
			got := resp.Header.Get("X-Request-Id")
			if tt.wantEcho != (got == tt.sent) {
				t.Errorf("X-Request-Id %q answered with %q; want echoed: %v", tt.sent, got, tt.wantEcho)
			}
			if _, err := uuid.Parse(got); !tt.wantEcho && err != nil {
				t.Errorf("generated X-Request-Id %q is not a UUID", got)
			}
			if !strings.Contains(logs.String(), `"request_id":"`+got+`"`) {
				t.Errorf("the access log does not carry request_id %q:\n%s", got, logs)
			}
		})
	}
}

// TestLifecycle drives one job through the API over a real HTTP connection.
func TestLifecycle(t *testing.T) {
	srv, _ := newServer(t)
	ts := httptest.NewServer(srv)
	t.Cleanup(ts.Close)

	post := func(path, body string, want int) map[string]any {
		t.Helper()
		resp, err := ts.Client().Post(ts.URL+path, "application/json", strings.NewReader(body))
		if err != nil {
			t.Fatal(err)
		}
		defer resp.Body.Close()
		var v map[string]any
		if err := json.NewDecoder(resp.Body).Decode(&v); err != nil {
			t.Fatalf("POST %s: %v", path, err)
		}
		if resp.StatusCode != want {
			t.Fatalf("POST %s = %d %v, want %d", path, resp.StatusCode, v, want)
		}
		return v
	}

	enqueued := post("/v1/queues/mail/jobs", `{"payload":{"to":"ada"},"priority":2}`, 201)
	id := enqueued["id"].(string)
	claimed := post("/v1/queues/mail/claim", `{"worker":"w1","limit":10,"lease_seconds":30}`, 200)
	if jobs := claimed["jobs"].([]any); len(jobs) != 1 || jobs[0].(map[string]any)["id"] != id {
		t.Fatalf("claim returned %v, want job %s", claimed, id)
	}
	post("/v1/jobs/"+id+"/heartbeat", `{"worker":"w1","lease_seconds":60}`, 200)
	done := post("/v1/jobs/"+id+"/complete", `{"worker":"w1","result":{"ok":true}}`, 200)

	want := map[string]any{
		"id": id, "queue": "mail", "state": "succeeded", "payload": map[string]any{"to": "ada"},
		"result": map[string]any{"ok": true}, "last_error": nil, "attempt": float64(1), "max_attempts": float64(5),
		"priority": float64(2), "lease_expires_at": nil, "worker": nil,
	}
	for _, k := range []string{"run_at", "created_at", "updated_at"} {
		want[k] = done[k] // times are checked by the store contract
	}
	if diff := cmp.Diff(want, done); diff != "" {
		t.Errorf("completed job (-want +got):\n%s", diff)
	}

	resp, err := ts.Client().Get(ts.URL + "/v1/queues/mail/stats")
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	var stats map[string]int
	if err := json.NewDecoder(resp.Body).Decode(&stats); err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(map[string]int{"queued": 0, "running": 0, "succeeded": 1, "dead": 0, "cancelled": 0}, stats); diff != "" {
		t.Errorf("stats (-want +got):\n%s", diff)
	}
}

func TestMetricsUseRouteTemplates(t *testing.T) {
	srv, _ := newServer(t)
	id := uuid.New().String()
	do(t, srv, "GET", "/v1/jobs/"+id, "")
	do(t, srv, "GET", "/nowhere", "")
	resp, _ := do(t, srv, "GET", "/metrics", "")
	text, err := io.ReadAll(resp.Body)
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{
		`jobq_http_requests_total{method="GET",route="/v1/jobs/{id}",status="404"} 1`,
		`jobq_http_requests_total{method="GET",route="unmatched",status="404"} 1`,
		`jobq_http_request_duration_seconds_count{method="GET",route="/v1/jobs/{id}"} 1`,
	} {
		if !bytes.Contains(text, []byte(want)) {
			t.Errorf("/metrics lacks %s", want)
		}
	}
	if bytes.Contains(text, []byte(id)) {
		t.Errorf("/metrics contains the job id %s: routes must be templates", id)
	}
}
