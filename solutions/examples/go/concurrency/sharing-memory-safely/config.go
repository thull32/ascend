// Command config publishes a configuration that every request reads and a
// reload replaces, with atomic.Pointer: readers never lock, and each sees
// one whole version.
package main

import (
	"fmt"
	"maps"
	"sync/atomic"
)

type Config struct {
	Version int
	Limits  map[string]int // never modified after the Config is published
}

type Server struct {
	cfg atomic.Pointer[Config] // set by New; replaced whole, never modified
}

func New(c *Config) *Server {
	s := &Server{}
	s.cfg.Store(c)
	return s
}

// Limit is called on every request.
func (s *Server) Limit(route string) int {
	return s.cfg.Load().Limits[route]
}

// SetLimit publishes a new version with one limit changed: copy, change,
// swap. Writing into the current Config's map instead would race with every
// reader, atomic pointer or not. CompareAndSwap retries if another update
// was published in between.
func (s *Server) SetLimit(route string, n int) {
	for {
		old := s.cfg.Load()
		next := &Config{Version: old.Version + 1, Limits: maps.Clone(old.Limits)}
		next.Limits[route] = n
		if s.cfg.CompareAndSwap(old, next) {
			return
		}
	}
}

func main() {
	s := New(&Config{Version: 1, Limits: map[string]int{"/search": 100}})
	s.SetLimit("/search", 50)
	fmt.Println(s.cfg.Load().Version, s.Limit("/search"))
}
