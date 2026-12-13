package exercise

import (
	"hash/maphash"
	"sync"
)

const shardCount = 8

type shard struct {
	mu     sync.Mutex
	counts map[string]int // guarded by mu
}

// Counter counts events by name. Names are spread over several shards, each
// with its own lock, so goroutines counting different names rarely wait for
// each other. It is safe for concurrent use.
type Counter struct {
	seed   maphash.Seed
	shards [shardCount]shard
}

// NewCounter returns an empty Counter.
func NewCounter() *Counter {
	c := &Counter{seed: maphash.MakeSeed()}
	for i := range c.shards {
		c.shards[i].counts = make(map[string]int)
	}
	return c
}

func (c *Counter) shardFor(name string) *shard {
	return &c.shards[maphash.String(c.seed, name)%shardCount]
}

// Inc counts one event called name.
func (c *Counter) Inc(name string) {
	s := c.shardFor(name)
	s.mu.Lock()
	defer s.mu.Unlock()
	s.counts[name]++
}

// Get returns how many events called name have been counted.
func (c *Counter) Get(name string) int {
	s := c.shardFor(name)
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.counts[name]
}

// Total returns how many events have been counted, across all names.
func (c *Counter) Total() int {
	total := 0
	for i := range c.shards {
		s := &c.shards[i] // the shard itself, not a copy of it
		s.mu.Lock()
		for _, n := range s.counts {
			total += n
		}
		s.mu.Unlock()
	}
	return total
}
