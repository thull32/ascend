package exercise

import (
	"context"
	"sync"
	"time"

	"golang.org/x/sync/singleflight"
)

// LoadTimeout bounds a load that no caller is waiting on any more.
const LoadTimeout = 5 * time.Second

// Cache is a read-through cache in front of a slow loader.
type Cache struct {
	load func(ctx context.Context, key string) (string, error)

	// loads makes concurrent misses on one key share a single load.
	loads singleflight.Group

	mu sync.Mutex // guards m
	m  map[string]string
}

// NewCache returns an empty cache that loads missing keys with load.
func NewCache(load func(ctx context.Context, key string) (string, error)) *Cache {
	return &Cache{load: load, m: make(map[string]string)}
}

func (c *Cache) cached(key string) (string, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	v, ok := c.m[key]
	return v, ok
}

// Get returns the value for key, loading and caching it on a miss.
// Errors are not cached.
func (c *Cache) Get(ctx context.Context, key string) (string, error) {
	if v, ok := c.cached(key); ok {
		return v, nil
	}
	ch := c.loads.DoChan(key, func() (any, error) {
		// The load is shared by every caller waiting on key, so no single
		// caller's cancellation may stop it; it gets its own deadline.
		ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), LoadTimeout)
		defer cancel()
		v, err := c.load(ctx, key)
		if err == nil {
			c.mu.Lock()
			c.m[key] = v
			c.mu.Unlock()
		}
		return v, err
	})
	select {
	case r := <-ch:
		if r.Err != nil {
			return "", r.Err
		}
		return r.Val.(string), nil
	case <-ctx.Done():
		// This caller stops waiting; the load carries on for the others.
		return "", ctx.Err()
	}
}
