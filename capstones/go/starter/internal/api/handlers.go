package api

import (
	"encoding/json"
	"net/http"
	"time"
	"uuid"

	"example.com/jobq/internal/job"
)

// Each handler decodes and validates its request (see readJSON), calls the
// store, and writes the response, or returns the error to answer with.

// enqueue serves POST /v1/queues/{queue}/jobs, with its Idempotency-Key.
func (s *Server) enqueue(w http.ResponseWriter, r *http.Request) error {
	panic("TODO(milestone 2)")
}

// get serves GET /v1/jobs/{id}.
func (s *Server) get(w http.ResponseWriter, r *http.Request) error {
	panic("TODO(milestone 2)")
}

// cancel serves DELETE /v1/jobs/{id}.
func (s *Server) cancel(w http.ResponseWriter, r *http.Request) error {
	panic("TODO(milestone 2)")
}

// claim serves POST /v1/queues/{queue}/claim.
func (s *Server) claim(w http.ResponseWriter, r *http.Request) error {
	panic("TODO(milestone 2): answer {\"jobs\": []}, never null, when nothing is ready")
}

// heartbeat serves POST /v1/jobs/{id}/heartbeat.
func (s *Server) heartbeat(w http.ResponseWriter, r *http.Request) error {
	panic("TODO(milestone 2)")
}

// complete serves POST /v1/jobs/{id}/complete.
func (s *Server) complete(w http.ResponseWriter, r *http.Request) error {
	panic("TODO(milestone 2)")
}

// fail serves POST /v1/jobs/{id}/fail.
func (s *Server) fail(w http.ResponseWriter, r *http.Request) error {
	panic("TODO(milestone 2)")
}

// stats serves GET /v1/queues/{queue}/stats.
func (s *Server) stats(w http.ResponseWriter, r *http.Request) error {
	panic("TODO(milestone 2)")
}

// healthz serves GET /healthz.
func (s *Server) healthz(w http.ResponseWriter, r *http.Request) error {
	panic("TODO(milestone 2)")
}

// readyz serves GET /readyz.
func (s *Server) readyz(w http.ResponseWriter, r *http.Request) error {
	panic("TODO(milestone 2); milestone 4 adds the shutdown")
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
	panic("TODO(milestone 2)")
}
