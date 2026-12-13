package main

import (
	"fmt"
	"time"
)

type Job struct {
	Running        bool
	Attempt        int
	MaxAttempts    int
	LeaseExpiresAt time.Time
}

// LeaseExpired reports whether j is running on a lease that has run out.
func (j *Job) LeaseExpired(now time.Time) bool {
	return j.Running && now.After(j.LeaseExpiresAt)
}

// Ready reports whether a claim may take j back from its worker.
func (j *Job) Ready(now time.Time) bool {
	return j.LeaseExpired(now) && j.Attempt < j.MaxAttempts
}

func main() {
	expiry := time.Date(2026, 3, 1, 12, 1, 0, 0, time.UTC)
	j := Job{Running: true, Attempt: 1, MaxAttempts: 3, LeaseExpiresAt: expiry}
	fmt.Println(j.Ready(expiry), j.Ready(expiry.Add(time.Microsecond)))
}
