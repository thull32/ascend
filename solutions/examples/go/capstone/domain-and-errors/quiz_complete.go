package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"time"
)

var ErrLeaseLost = errors.New("the worker does not hold a live lease on the job")

type Job struct {
	State          string
	Result         json.RawMessage
	Worker         string
	LeaseExpiresAt time.Time
	UpdatedAt      time.Time
}

func (j *Job) heldBy(worker string, now time.Time) bool {
	return j.State == "running" && j.Worker == worker && now.Before(j.LeaseExpiresAt)
}

func (j *Job) finish(state string, now time.Time) {
	j.State, j.Worker, j.LeaseExpiresAt, j.UpdatedAt = state, "", time.Time{}, now
}

// Complete records that j succeeded with result.
func (j *Job) Complete(worker string, result json.RawMessage, now time.Time) error {
	j.Result = result
	if !j.heldBy(worker, now) {
		return ErrLeaseLost
	}
	j.finish("succeeded", now)
	return nil
}

func main() {
	now := time.Now()
	j := &Job{State: "running", Worker: "w2", LeaseExpiresAt: now.Add(time.Minute)}
	err := j.Complete("w1", json.RawMessage(`{"stale":true}`), now)
	fmt.Println(err, string(j.Result))
}
