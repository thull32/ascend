package exercise

import (
	"context"
	"errors"
	"fmt"
	"sync"
	"time"
)

// Cart holds the quantities a customer has chosen, by SKU. It is safe for
// concurrent use.
type Cart struct {
	mu    sync.Mutex
	items map[string]int
}

// NewCart returns an empty cart.
func NewCart() *Cart {
	return &Cart{items: map[string]int{}}
}

// Add puts qty units of a SKU in the cart.
func (c *Cart) Add(skuID string, qty int) error {
	if qty <= 0 {
		return errors.New("quantity must be positive")
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.items[skuID] += qty
	return nil
}

// Has reports whether the cart holds at least one unit of sku.
func (c *Cart) Has(sku string) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.items[sku] > 0
}

// Total prices every item and returns the cart's total in cents. Pricing
// gives up after two seconds.
func (c *Cart) Total(ctx context.Context, price func(ctx context.Context, sku string) (int, error)) (int, error) {
	ctx, cancel := context.WithTimeout(ctx, 2*time.Second)
	defer cancel()
	c.mu.Lock()
	defer c.mu.Unlock()
	total := 0
	for sku, qty := range c.items {
		p, err := price(ctx, sku)
		if err != nil {
			return 0, fmt.Errorf("pricing %s: %w", sku, err)
		}
		total += p * qty
	}
	return total, nil
}
