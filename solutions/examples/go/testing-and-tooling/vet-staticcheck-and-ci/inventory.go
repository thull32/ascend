// Package inventory is the lesson's opening: it compiles, go test's share of
// vet finds one bug (printf), and go vet finds two more (copylocks, lostcancel).
package inventory

import (
	"context"
	"fmt"
	"log"
	"sync"
	"time"
)

// Stock counts units per SKU. It is safe for concurrent use.
type Stock struct {
	mu    sync.Mutex
	units map[string]int
}

// Report logs the stock level of one SKU.
func (s Stock) Report(sku string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	log.Printf("%s: %d units left", s.units[sku])
}

// Reserve takes n units of sku, giving up after a second.
func (s *Stock) Reserve(ctx context.Context, sku string, n int, store func(context.Context) error) error {
	ctx, _ = context.WithTimeout(ctx, time.Second)
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.units[sku] < n {
		return fmt.Errorf("reserve %d of %s: only %d left", n, sku, s.units[sku])
	}
	s.units[sku] -= n
	return store(ctx)
}
