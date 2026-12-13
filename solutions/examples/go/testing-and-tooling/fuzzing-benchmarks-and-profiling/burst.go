// Package burst is the lesson's tracer example: requests that share a cache
// whose slow load runs while holding the lock. The CPU profile of TestBurst is
// nearly empty; the trace and the block profile show where the time went.
package burst

import (
	"context"
	"fmt"
	"runtime/trace"
	"strings"
	"sync"
	"testing"
	"time"
)

type cache struct {
	mu   sync.Mutex
	data map[string]string
}

// get returns the cached value for key, loading it on a miss. The load is
// slow (a network call, here a sleep) and happens while holding the lock.
func (c *cache) get(key string) string {
	c.mu.Lock()
	defer c.mu.Unlock()
	v, ok := c.data[key]
	if !ok {
		time.Sleep(2 * time.Millisecond)
		v = strings.ToUpper(key)
		c.data[key] = v
	}
	return v
}

// handle serves one request: a lookup, then some rendering.
func handle(ctx context.Context, c *cache, key string) string {
	ctx, task := trace.NewTask(ctx, "request")
	defer task.End()
	var v string
	trace.WithRegion(ctx, "lookup", func() { v = c.get(key) })
	var out string
	trace.WithRegion(ctx, "render", func() { out = strings.Repeat(v, 100) })
	return out
}

// TestBurst sends 200 requests for 100 distinct keys at once.
func TestBurst(t *testing.T) {
	c := &cache{data: map[string]string{}}
	start := time.Now()
	var wg sync.WaitGroup
	for i := range 200 {
		wg.Go(func() { handle(context.Background(), c, fmt.Sprint("key-", i%100)) })
	}
	wg.Wait()
	t.Logf("200 requests took %v", time.Since(start))
}
