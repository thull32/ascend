// Package inventory is the first quiz question: the format string is right,
// go test passes, and go vet still reports the copied lock.
package inventory

import (
	"log"
	"sync"
)

// Stock counts units per SKU. It is safe for concurrent use.
type Stock struct {
	mu    sync.Mutex
	units map[string]int
}

func (s Stock) Report(sku string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	log.Printf("%s: %d units left", sku, s.units[sku])
}
