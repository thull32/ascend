package exercise

import (
	"errors"
	"fmt"
	"sync"
)

// RateSource returns how many euros one unit of a currency is worth.
type RateSource func(code string) (float64, error)

// Converter converts amounts into euros. Create one with NewConverter; it is
// safe for concurrent use.
type Converter struct {
	source RateSource

	mu    sync.Mutex
	rates map[string]float64 // cached rates, by currency code
}

// NewConverter returns a Converter that looks rates up in src and caches
// each one after its first use.
func NewConverter(src RateSource) *Converter {
	return &Converter{source: src, rates: map[string]float64{"EUR": 1}}
}

// ToEuros converts amount, in the currency with the given code, into euros.
func (c *Converter) ToEuros(amount float64, code string) (float64, error) {
	if c.source == nil {
		return 0, errors.New("exercise: Converter has no rate source; create it with NewConverter")
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	rate, ok := c.rates[code]
	if !ok {
		var err error
		rate, err = c.source(code)
		if err != nil {
			return 0, fmt.Errorf("rate for %s: %w", code, err)
		}
		c.rates[code] = rate
	}
	return amount * rate, nil
}
