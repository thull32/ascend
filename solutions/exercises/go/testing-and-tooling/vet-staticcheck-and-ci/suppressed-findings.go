package exercise

import (
	"fmt"
	"strings"
)

// Order is a request to buy Qty units of SKU.
type Order struct {
	SKU string
	Qty int
}

// ValidationError lists every problem found in an order.
type ValidationError struct {
	Problems []string
}

func (e *ValidationError) Error() string {
	return "invalid order: " + strings.Join(e.Problems, "; ")
}

// add records a problem, creating the error on first use.
func (e *ValidationError) add(problem string) *ValidationError {
	if e == nil {
		e = &ValidationError{}
	}
	e.Problems = append(e.Problems, problem)
	return e
}

// validate returns a *ValidationError listing every problem with o, or nil.
func validate(o Order) error {
	var verr *ValidationError
	if o.SKU == "" {
		verr = verr.add("missing SKU")
	}
	if o.Qty <= 0 {
		verr = verr.add("quantity must be positive")
	}
	if verr == nil {
		return nil // a nil *ValidationError would make a non-nil error
	}
	return verr
}

// Submit validates o and, if it is valid, reserves its stock. It returns the
// *ValidationError for an invalid order and the reservation's error, wrapped,
// if reserving fails.
func Submit(o Order, reserve func(sku string, qty int) error) error {
	if err := validate(o); err != nil {
		return err
	}
	if err := reserve(o.SKU, o.Qty); err != nil {
		return fmt.Errorf("reserving %d of %s: %w", o.Qty, o.SKU, err)
	}
	return nil
}
