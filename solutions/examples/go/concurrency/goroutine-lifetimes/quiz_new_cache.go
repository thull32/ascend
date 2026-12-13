package cache

import (
	"sync"
	"time"
)

type Cache struct {
	mu   sync.Mutex
	data map[string]string
}

func (c *Cache) set(m map[string]string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.data = m
}

func NewCache(load func() map[string]string) *Cache {
	c := &Cache{data: load()}
	go func() {
		for range time.Tick(time.Minute) {
			c.set(load())
		}
	}()
	return c
}
