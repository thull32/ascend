package worker_test

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"
	"uuid"

	"example.com/jobq/internal/api"
	"example.com/jobq/internal/job"
	"example.com/jobq/internal/memstore"
	"example.com/jobq/internal/worker"
)

// The worker is tested against the real API over HTTP, on an in-memory store
// the test can inspect: a fake server would only test the fake.

type harness struct {
	store  *memstore.Store
	url    string
	queue  string
	logger *slog.Logger // the worker's; discard unless a test reads it
}

func newHarness(t *testing.T, wrap func(http.Handler) http.Handler) *harness {
	t.Helper()
	store := memstore.New(time.Millisecond)
	var h http.Handler = api.New(store, discard)
	if wrap != nil {
		h = wrap(h)
	}
	ts := httptest.NewServer(h)
	t.Cleanup(ts.Close)
	return &harness{store: store, url: ts.URL, queue: "work", logger: discard}
}

var discard = slog.New(slog.DiscardHandler)

func (h *harness) enqueue(t *testing.T, payload string, maxAttempts int) uuid.UUID {
	t.Helper()
	j, _, err := h.store.Enqueue(t.Context(), job.Spec{Queue: h.queue, Payload: json.RawMessage(payload), MaxAttempts: maxAttempts})
	if err != nil {
		t.Fatal(err)
	}
	return j.ID
}

// start runs a worker until the returned stop is called; stop waits for Run
// to return and reports how long that took.
func (h *harness) start(t *testing.T, cfg worker.Config) (stop func() time.Duration) {
	t.Helper()
	cfg.URL, cfg.Queue, cfg.ID = h.url, h.queue, "w1"
	cfg.Poll = 5 * time.Millisecond
	if cfg.Lease == 0 {
		cfg.Lease = 30 * time.Second
	}
	ctx, cancel := context.WithCancel(t.Context())
	done := make(chan struct{})
	go func() {
		defer close(done)
		worker.New(cfg, http.DefaultClient, h.logger).Run(ctx)
	}()
	stopped := false
	stop = func() time.Duration {
		if stopped {
			return 0
		}
		stopped = true
		start := time.Now()
		cancel()
		<-done
		return time.Since(start)
	}
	t.Cleanup(func() { stop() })
	return stop
}

// wait polls job id until it is in state want.
func (h *harness) wait(t *testing.T, id uuid.UUID, want job.State) job.Job {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for {
		j, err := h.store.Get(t.Context(), id)
		if err != nil {
			t.Fatal(err)
		}
		if j.State == want {
			return j
		}
		if time.Now().After(deadline) {
			t.Fatalf("job %v is %s, still not %s: %+v", id, j.State, want, j)
		}
		time.Sleep(5 * time.Millisecond)
	}
}

func TestRunsJobs(t *testing.T) {
	h := newHarness(t, nil)
	echo := h.enqueue(t, `{"kind":"echo","value":"hi"}`, 5)
	fail := h.enqueue(t, `{"kind":"fail","error":"nope"}`, 2)
	unknown := h.enqueue(t, `{"kind":"resize"}`, 5)
	h.start(t, worker.Config{Concurrency: 2})

	if j := h.wait(t, echo, job.Succeeded); string(j.Result) != `"hi"` {
		t.Errorf("echo result = %s, want \"hi\"", j.Result)
	}
	if j := h.wait(t, fail, job.Dead); j.Attempt != 2 || j.LastError != "nope" {
		t.Errorf("fail job = attempt %d, last error %q; want attempt 2, %q", j.Attempt, j.LastError, "nope")
	}
	if j := h.wait(t, unknown, job.Dead); j.Attempt != 1 || !strings.Contains(j.LastError, "resize") {
		t.Errorf("unknown kind = attempt %d, last error %q; want no retry and an error naming the kind", j.Attempt, j.LastError)
	}
}

func TestConcurrencyIsBounded(t *testing.T) {
	var running, most atomic.Int64
	// Count jobs between their claim and their completion, as the server
	// sees them.
	h := newHarness(t, func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if strings.HasSuffix(r.URL.Path, "/complete") {
				running.Add(-1)
			}
			rec := httptest.NewRecorder()
			next.ServeHTTP(rec, r)
			if strings.HasSuffix(r.URL.Path, "/claim") {
				var resp struct{ Jobs []json.RawMessage }
				if err := json.Unmarshal(rec.Body.Bytes(), &resp); err != nil {
					t.Errorf("decoding a claim's response: %v", err)
				}
				most.Store(max(most.Load(), running.Add(int64(len(resp.Jobs)))))
			}
			for k, v := range rec.Header() {
				w.Header()[k] = v
			}
			w.WriteHeader(rec.Code)
			w.Write(rec.Body.Bytes())
		})
	})
	var ids []uuid.UUID
	for range 12 {
		ids = append(ids, h.enqueue(t, `{"kind":"sleep","ms":30}`, 1))
	}
	h.start(t, worker.Config{Concurrency: 3})
	for _, id := range ids {
		h.wait(t, id, job.Succeeded)
	}
	if got := most.Load(); got != 3 {
		t.Errorf("at most %d jobs were held at once, want 3 (the concurrency)", got)
	}
}

func TestDrainLetsRunningJobsFinish(t *testing.T) {
	h := newHarness(t, nil)
	id := h.enqueue(t, `{"kind":"sleep","ms":200}`, 1)
	stop := h.start(t, worker.Config{Concurrency: 1, ShutdownTimeout: 10 * time.Second})
	h.wait(t, id, job.Running)
	queued := h.enqueue(t, `{"kind":"echo"}`, 1)

	stop()
	if j, _ := h.store.Get(t.Context(), id); j.State != job.Succeeded {
		t.Errorf("after the drain the running job is %s, want succeeded", j.State)
	}
	if j, _ := h.store.Get(t.Context(), queued); j.State != job.Queued {
		t.Errorf("a draining worker claimed another job: it is %s, want queued", j.State)
	}
}

func TestShutdownTimeoutCancelsJobs(t *testing.T) {
	h := newHarness(t, nil)
	var logs bytes.Buffer // read only after Run has returned
	h.logger = slog.New(slog.NewJSONHandler(&logs, nil))
	id := h.enqueue(t, `{"kind":"sleep","ms":60000}`, 1)
	stop := h.start(t, worker.Config{Concurrency: 1, ShutdownTimeout: 50 * time.Millisecond})
	h.wait(t, id, job.Running)

	if took := stop(); took > 5*time.Second {
		t.Errorf("Run took %v to return after a 50ms shutdown timeout", took)
	}
	if j, _ := h.store.Get(t.Context(), id); j.State != job.Running {
		t.Errorf("a cancelled job is %s, want running: left to its lease, not reported", j.State)
	}
	if want := `"cause":"the shutdown timeout ran out"`; !strings.Contains(logs.String(), want) {
		t.Errorf("the cancelled job's log does not say why (%s):\n%s", want, logs.String())
	}
}

func TestLostLeaseCancelsTheJob(t *testing.T) {
	var completes atomic.Int64
	h := newHarness(t, func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			switch {
			case strings.HasSuffix(r.URL.Path, "/heartbeat"):
				w.Header().Set("Content-Type", "application/json")
				w.WriteHeader(http.StatusConflict)
				io.WriteString(w, `{"error":{"code":"lease_lost","message":"gone"}}`)
				return
			case strings.HasSuffix(r.URL.Path, "/complete"), strings.HasSuffix(r.URL.Path, "/fail"):
				completes.Add(1)
			}
			next.ServeHTTP(w, r)
		})
	})
	id := h.enqueue(t, `{"kind":"sleep","ms":60000}`, 1)
	stop := h.start(t, worker.Config{Concurrency: 1, Lease: time.Second}) // a heartbeat every 333ms
	h.wait(t, id, job.Running)
	echo := h.enqueue(t, `{"kind":"echo"}`, 1)
	// The sleep is cancelled at its first heartbeat, freeing the only slot.
	h.wait(t, echo, job.Succeeded)
	stop()
	if got := completes.Load(); got != 1 {
		t.Errorf("the worker reported %d outcomes, want 1 (the echo's): a job whose lease is lost is not reported", got)
	}
}
