package api

import (
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"net/http"
	"time"
	"uuid"

	"example.com/jobq/internal/job"
)

func (s *Server) enqueue(w http.ResponseWriter, r *http.Request) error {
	var req struct {
		Payload     json.RawMessage `json:"payload"`
		RunAt       *time.Time      `json:"run_at"`
		MaxAttempts *int            `json:"max_attempts"`
		Priority    *int            `json:"priority"`
	}
	body, err := readJSON(w, r, &req)
	if err != nil {
		return err
	}
	spec := job.Spec{
		Queue:          r.PathValue("queue"),
		Payload:        req.Payload,
		MaxAttempts:    valueOr(req.MaxAttempts, job.DefaultMaxAttempts),
		Priority:       valueOr(req.Priority, 0),
		IdempotencyKey: r.Header.Get("Idempotency-Key"),
	}
	if req.RunAt != nil {
		// Postgres keeps microseconds; truncating here makes every store
		// return the same time, and the one the client will see later.
		spec.RunAt = req.RunAt.UTC().Truncate(time.Microsecond)
	}
	if spec.IdempotencyKey != "" {
		sum := sha256.Sum256(body)
		spec.Fingerprint = sum[:]
	}
	if err := spec.Validate(); err != nil {
		return err
	}
	j, created, err := s.store.Enqueue(r.Context(), spec)
	if err != nil {
		return err
	}
	if !created {
		writeJSON(w, http.StatusOK, toJSON(j))
		return nil
	}
	s.metrics.enqueued.WithLabelValues(j.Queue).Inc()
	w.Header().Set("Location", "/v1/jobs/"+j.ID.String())
	writeJSON(w, http.StatusCreated, toJSON(j))
	return nil
}

func (s *Server) get(w http.ResponseWriter, r *http.Request) error {
	id, err := jobID(r)
	if err != nil {
		return err
	}
	j, err := s.store.Get(r.Context(), id)
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusOK, toJSON(j))
	return nil
}

func (s *Server) cancel(w http.ResponseWriter, r *http.Request) error {
	id, err := jobID(r)
	if err != nil {
		return err
	}
	j, err := s.store.Cancel(r.Context(), id)
	if err != nil {
		return err
	}
	s.metrics.jobFinished(j)
	writeJSON(w, http.StatusOK, toJSON(j))
	return nil
}

func (s *Server) claim(w http.ResponseWriter, r *http.Request) error {
	var req struct {
		Worker       *string `json:"worker"`
		Limit        *int    `json:"limit"`
		LeaseSeconds *int    `json:"lease_seconds"`
	}
	if _, err := readJSON(w, r, &req); err != nil {
		return err
	}
	queue := r.PathValue("queue")
	if err := job.ValidateQueue(queue); err != nil {
		return err
	}
	worker, err := validWorker(req.Worker)
	if err != nil {
		return err
	}
	if req.Limit == nil {
		return missing("limit")
	}
	if err := job.ValidateLimit(*req.Limit); err != nil {
		return err
	}
	lease, err := validLease(req.LeaseSeconds)
	if err != nil {
		return err
	}
	claimed, expired, err := s.store.Claim(r.Context(), queue, worker, *req.Limit, lease)
	if err != nil {
		return err
	}
	for _, j := range expired {
		s.logger.InfoContext(r.Context(), "job dead: its lease expired on the last attempt",
			"job_id", j.ID, "queue", j.Queue, "attempt", j.Attempt)
		s.metrics.jobFinished(j)
	}
	resp := struct {
		Jobs []jobJSON `json:"jobs"`
	}{Jobs: make([]jobJSON, 0, len(claimed))} // [] rather than null when empty
	for _, j := range claimed {
		resp.Jobs = append(resp.Jobs, toJSON(j))
	}
	writeJSON(w, http.StatusOK, resp)
	return nil
}

func (s *Server) heartbeat(w http.ResponseWriter, r *http.Request) error {
	var req struct {
		Worker       *string `json:"worker"`
		LeaseSeconds *int    `json:"lease_seconds"`
	}
	if _, err := readJSON(w, r, &req); err != nil {
		return err
	}
	worker, err := validWorker(req.Worker)
	if err != nil {
		return err
	}
	lease, err := validLease(req.LeaseSeconds)
	if err != nil {
		return err
	}
	id, err := jobID(r)
	if err != nil {
		return err
	}
	j, err := s.store.Heartbeat(r.Context(), id, worker, lease)
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusOK, toJSON(j))
	return nil
}

func (s *Server) complete(w http.ResponseWriter, r *http.Request) error {
	var req struct {
		Worker *string         `json:"worker"`
		Result json.RawMessage `json:"result"`
	}
	if _, err := readJSON(w, r, &req); err != nil {
		return err
	}
	worker, err := validWorker(req.Worker)
	if err != nil {
		return err
	}
	if string(req.Result) == "null" {
		req.Result = nil // the spec makes null and absent the same
	}
	id, err := jobID(r)
	if err != nil {
		return err
	}
	j, err := s.store.Complete(r.Context(), id, worker, req.Result)
	if err != nil {
		return err
	}
	s.metrics.jobFinished(j)
	writeJSON(w, http.StatusOK, toJSON(j))
	return nil
}

func (s *Server) fail(w http.ResponseWriter, r *http.Request) error {
	var req struct {
		Worker *string `json:"worker"`
		Error  *string `json:"error"`
		Retry  *bool   `json:"retry"`
	}
	if _, err := readJSON(w, r, &req); err != nil {
		return err
	}
	worker, err := validWorker(req.Worker)
	if err != nil {
		return err
	}
	msg := valueOr(req.Error, "")
	if err := job.ValidateFailure(msg); err != nil {
		return err
	}
	id, err := jobID(r)
	if err != nil {
		return err
	}
	j, err := s.store.Fail(r.Context(), id, worker, msg, valueOr(req.Retry, true))
	if err != nil {
		return err
	}
	if j.State.Terminal() {
		s.metrics.jobFinished(j)
	}
	writeJSON(w, http.StatusOK, toJSON(j))
	return nil
}

func (s *Server) stats(w http.ResponseWriter, r *http.Request) error {
	queue := r.PathValue("queue")
	if err := job.ValidateQueue(queue); err != nil {
		return err
	}
	st, err := s.store.Stats(r.Context(), queue)
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusOK, map[job.State]int{
		job.Queued:    st.Queued,
		job.Running:   st.Running,
		job.Succeeded: st.Succeeded,
		job.Dead:      st.Dead,
		job.Cancelled: st.Cancelled,
	})
	return nil
}

func (s *Server) healthz(w http.ResponseWriter, r *http.Request) error {
	writeJSON(w, http.StatusOK, map[string]string{"status": "ok"})
	return nil
}

func (s *Server) readyz(w http.ResponseWriter, r *http.Request) error {
	if s.draining.Load() {
		return errShuttingDown
	}
	if err := s.store.Ping(r.Context()); err != nil {
		return fmt.Errorf("%w: %w", errNotReady, err)
	}
	writeJSON(w, http.StatusOK, map[string]string{"status": "ok"})
	return nil
}

// jobJSON is a job as the API shows it: every member present, null where it
// does not apply.
type jobJSON struct {
	ID             uuid.UUID       `json:"id"`
	Queue          string          `json:"queue"`
	State          job.State       `json:"state"`
	Payload        json.RawMessage `json:"payload"`
	Result         json.RawMessage `json:"result"` // a nil RawMessage encodes as null
	LastError      *string         `json:"last_error"`
	Attempt        int             `json:"attempt"`
	MaxAttempts    int             `json:"max_attempts"`
	Priority       int             `json:"priority"`
	RunAt          time.Time       `json:"run_at"`
	LeaseExpiresAt *time.Time      `json:"lease_expires_at"`
	Worker         *string         `json:"worker"`
	CreatedAt      time.Time       `json:"created_at"`
	UpdatedAt      time.Time       `json:"updated_at"`
}

func toJSON(j job.Job) jobJSON {
	v := jobJSON{
		ID:          j.ID,
		Queue:       j.Queue,
		State:       j.State,
		Payload:     j.Payload,
		Result:      j.Result,
		Attempt:     j.Attempt,
		MaxAttempts: j.MaxAttempts,
		Priority:    j.Priority,
		RunAt:       j.RunAt,
		CreatedAt:   j.CreatedAt,
		UpdatedAt:   j.UpdatedAt,
	}
	if j.LastError != "" {
		v.LastError = new(j.LastError)
	}
	if j.Worker != "" {
		v.Worker = new(j.Worker)
		v.LeaseExpiresAt = new(j.LeaseExpiresAt)
	}
	return v
}

// jobID parses the {id} in the path. A malformed id names no job, so it is
// not found rather than a bad request.
func jobID(r *http.Request) (uuid.UUID, error) {
	id, err := uuid.Parse(r.PathValue("id"))
	if err != nil {
		return uuid.UUID{}, job.ErrNotFound
	}
	return id, nil
}

func validWorker(w *string) (string, error) {
	if w == nil {
		return "", missing("worker")
	}
	return *w, job.ValidateWorker(*w)
}

func validLease(seconds *int) (time.Duration, error) {
	if seconds == nil {
		return 0, missing("lease_seconds")
	}
	if err := job.ValidateLease(*seconds); err != nil {
		return 0, err
	}
	return time.Duration(*seconds) * time.Second, nil
}

func missing(field string) error {
	return &job.ValidationError{Field: field, Reason: "is required"}
}

// valueOr returns *p, or def if p is nil: the default of an optional member.
func valueOr[T any](p *T, def T) T {
	if p == nil {
		return def
	}
	return *p
}
