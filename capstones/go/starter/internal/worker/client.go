package worker

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"time"
)

// requestTimeout bounds every call to the jobq API.
const requestTimeout = 10 * time.Second

// client calls the jobq API on behalf of one worker on one queue.
type client struct {
	http   *http.Client
	base   string // the server's URL, without a trailing slash
	queue  string
	worker string
}

// claimedJob is the part of a job the worker uses.
type claimedJob struct {
	ID      string          `json:"id"`
	Attempt int             `json:"attempt"`
	Payload json.RawMessage `json:"payload"`
}

// apiError is an error response from the API.
type apiError struct {
	Status  int
	Code    string
	Message string
}

func (e *apiError) Error() string {
	return fmt.Sprintf("%d %s: %s", e.Status, e.Code, e.Message)
}

func (c *client) claim(ctx context.Context, limit int, lease time.Duration) ([]claimedJob, error) {
	panic("TODO(milestone 4)")
}

func (c *client) heartbeat(ctx context.Context, id string, lease time.Duration) error {
	panic("TODO(milestone 4)")
}

func (c *client) complete(ctx context.Context, id string, result json.RawMessage) error {
	panic("TODO(milestone 4)")
}

func (c *client) fail(ctx context.Context, id, msg string, retry bool) error {
	panic("TODO(milestone 4)")
}
