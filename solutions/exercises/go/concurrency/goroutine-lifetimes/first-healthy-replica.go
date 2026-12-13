package exercise

import "context"

type result struct {
	replica string
	healthy bool
}

// FirstHealthy probes every replica concurrently and returns the first one
// whose probe reports healthy, or "", false if none is.
func FirstHealthy(ctx context.Context, replicas []string, probe func(context.Context, string) bool) (string, bool) {
	// Cancelled when we return: probes still running are told to give up.
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()

	// One slot per probe, so every probe can deliver its answer and exit
	// even after we have stopped reading.
	results := make(chan result, len(replicas))
	for _, r := range replicas {
		go func() {
			results <- result{r, probe(ctx, r)}
		}()
	}
	for range replicas {
		if res := <-results; res.healthy {
			return res.replica, true
		}
	}
	return "", false
}
