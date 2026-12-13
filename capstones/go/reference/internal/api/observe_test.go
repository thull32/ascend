package api

import (
	"bytes"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"example.com/jobq/internal/memstore"
)

// A handler that panics after starting its response cannot be answered with
// a 500: observe records the request, then drops the connection the way
// net/http does, by panicking with http.ErrAbortHandler.
func TestObservePanicAfterResponseStarted(t *testing.T) {
	var logs bytes.Buffer
	s := New(memstore.New(time.Second), slog.New(slog.NewJSONHandler(&logs, nil)))
	h := s.observe(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Write([]byte("half a respon"))
		panic("boom")
	}))
	defer func() {
		if v := recover(); v != http.ErrAbortHandler {
			t.Errorf("recovered %v, want http.ErrAbortHandler so that net/http drops the connection", v)
		}
		if n := strings.Count(logs.String(), `"level":"ERROR"`); n != 1 {
			t.Errorf("%d error lines, want 1:\n%s", n, logs.String())
		}
		if !strings.Contains(logs.String(), `"msg":"request"`) {
			t.Errorf("no access log line:\n%s", logs.String())
		}
	}()
	h.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest("GET", "/x", nil))
}
