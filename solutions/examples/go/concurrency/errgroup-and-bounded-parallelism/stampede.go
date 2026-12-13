// Command stampede sends 1,000 concurrent requests for the same cold key to a
// read-through cache, first without duplicate suppression and then with
// singleflight, and counts how many times the slow load ran.
package main

import (
	"context"
	"fmt"
	"sync"
	"sync/atomic"
	"time"

	"golang.org/x/sync/singleflight"
)

var loads atomic.Int32

// loadFromDB stands in for a 50ms query.
func loadFromDB(ctx context.Context, key string) (string, error) {
	loads.Add(1)
	select {
	case <-time.After(50 * time.Millisecond):
		return "value of " + key, nil
	case <-ctx.Done():
		return "", ctx.Err()
	}
}

type Cache struct {
	mu sync.Mutex // guards m
	m  map[string]string

	group singleflight.Group
}

func (c *Cache) lookup(key string) (string, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	v, ok := c.m[key]
	return v, ok
}

func (c *Cache) store(key, v string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.m[key] = v
}

// GetNaive is the habit: every request that misses runs its own load.
func (c *Cache) GetNaive(ctx context.Context, key string) (string, error) {
	if v, ok := c.lookup(key); ok {
		return v, nil
	}
	v, err := loadFromDB(ctx, key)
	if err != nil {
		return "", err
	}
	c.store(key, v)
	return v, nil
}

// Get runs one load per key at a time; requests that miss while it runs
// wait for it and share its result.
func (c *Cache) Get(ctx context.Context, key string) (string, error) {
	if v, ok := c.lookup(key); ok {
		return v, nil
	}
	v, err, _ := c.group.Do(key, func() (any, error) {
		v, err := loadFromDB(ctx, key)
		if err == nil {
			c.store(key, v)
		}
		return v, err
	})
	if err != nil {
		return "", err
	}
	return v.(string), nil
}

func storm(get func(context.Context, string) (string, error)) {
	loads.Store(0)
	var wg sync.WaitGroup
	for range 1000 {
		wg.Go(func() { get(context.Background(), "user:42") })
	}
	wg.Wait()
}

func main() {
	naive := &Cache{m: map[string]string{}}
	storm(naive.GetNaive)
	fmt.Printf("without singleflight: 1000 requests, loads run: %d\n", loads.Load())

	sf := &Cache{m: map[string]string{}}
	storm(sf.Get)
	fmt.Printf("with singleflight:    1000 requests, loads run: %d\n", loads.Load())
}
