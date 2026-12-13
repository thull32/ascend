package worker

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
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

// isLeaseLost reports whether err is the API saying that the worker's lease
// on a job is gone.
func isLeaseLost(err error) bool {
	apiErr, ok := errors.AsType[*apiError](err)
	return ok && apiErr.Code == "lease_lost"
}

func (c *client) claim(ctx context.Context, limit int, lease time.Duration) ([]claimedJob, error) {
	var resp struct {
		Jobs []claimedJob `json:"jobs"`
	}
	err := c.post(ctx, "/v1/queues/"+url.PathEscape(c.queue)+"/claim", map[string]any{
		"worker": c.worker, "limit": limit, "lease_seconds": int(lease.Seconds()),
	}, &resp)
	return resp.Jobs, err
}

func (c *client) heartbeat(ctx context.Context, id string, lease time.Duration) error {
	return c.post(ctx, "/v1/jobs/"+id+"/heartbeat", map[string]any{
		"worker": c.worker, "lease_seconds": int(lease.Seconds()),
	}, nil)
}

func (c *client) complete(ctx context.Context, id string, result json.RawMessage) error {
	return c.post(ctx, "/v1/jobs/"+id+"/complete", map[string]any{
		"worker": c.worker, "result": result,
	}, nil)
}

func (c *client) fail(ctx context.Context, id, msg string, retry bool) error {
	return c.post(ctx, "/v1/jobs/"+id+"/fail", map[string]any{
		"worker": c.worker, "error": msg, "retry": retry,
	}, nil)
}

// post sends body as JSON to path and decodes a successful response into
// out, if out is not nil. An error response is returned as an *apiError.
func (c *client) post(ctx context.Context, path string, body, out any) error {
	ctx, cancel := context.WithTimeout(ctx, requestTimeout)
	defer cancel()
	data, err := json.Marshal(body)
	if err != nil {
		return err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.base+path, bytes.NewReader(data))
	if err != nil {
		return err
	}
	req.Header.Set("Content-Type", "application/json")
	resp, err := c.http.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode >= 300 {
		apiErr := &apiError{Status: resp.StatusCode}
		var envelope struct {
			Error struct {
				Code    string `json:"code"`
				Message string `json:"message"`
			} `json:"error"`
		}
		if json.NewDecoder(io.LimitReader(resp.Body, 64<<10)).Decode(&envelope) == nil {
			apiErr.Code, apiErr.Message = envelope.Error.Code, envelope.Error.Message
		}
		return apiErr
	}
	if out == nil {
		return nil
	}
	if err := json.NewDecoder(resp.Body).Decode(out); err != nil {
		return fmt.Errorf("decoding the response to POST %s: %w", path, err)
	}
	return nil
}
