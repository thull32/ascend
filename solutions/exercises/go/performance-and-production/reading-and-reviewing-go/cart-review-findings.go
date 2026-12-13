package exercise

import (
	"errors"
	"fmt"
	"maps"
	"slices"
	"strings"
	"sync"
)

// ErrUnknownSKU is returned for a SKU that is not in the price list.
var ErrUnknownSKU = errors.New("unknown sku")

var errInvalidQuantity = errors.New("quantity must be positive")

// A Cart holds the lines of one order. It is safe for concurrent use.
type Cart struct {
	mu     sync.Mutex
	prices map[string]int // cents, per unit
	lines  map[string]int // quantity, per SKU
}

// NewCart returns an empty cart that prices SKUs from prices (in cents).
func NewCart(prices map[string]int) *Cart {
	return &Cart{prices: prices, lines: make(map[string]int)}
}

// Add adds qty units of sku to the cart.
func (c *Cart) Add(sku string, qty int) error {
	if qty <= 0 {
		return errInvalidQuantity
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if _, ok := c.prices[sku]; !ok {
		return fmt.Errorf("add %q: %w", sku, ErrUnknownSKU)
	}
	c.lines[sku] += qty
	return nil
}

// Total returns the price of everything in the cart, in cents.
func (c *Cart) Total() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.total()
}

// total is Total for a caller that holds c.mu.
func (c *Cart) total() int {
	total := 0
	for sku, qty := range c.lines {
		total += c.prices[sku] * qty
	}
	return total
}

// Receipt returns one line per SKU, sorted, then the total.
func (c *Cart) Receipt() string {
	c.mu.Lock()
	defer c.mu.Unlock()
	var b strings.Builder
	for _, sku := range slices.Sorted(maps.Keys(c.lines)) {
		qty := c.lines[sku]
		fmt.Fprintf(&b, "%s x%d %s\n", sku, qty, formatCents(qty*c.prices[sku]))
	}
	fmt.Fprintf(&b, "total %s\n", formatCents(c.total()))
	return b.String()
}

func formatCents(cents int) string {
	return fmt.Sprintf("%d.%02d", cents/100, cents%100)
}
