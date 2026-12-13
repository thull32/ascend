// Package order is the shop's domain: what an order is and what it costs.
// It imports nothing from the rest of the service.
package order

// An Order is a customer's purchase.
type Order struct {
	Customer string
	Cents    int64
}

// A DiscountPolicy decides how much to take off an order. Package order
// declares what it needs; package pricing provides it.
type DiscountPolicy interface {
	Discount(o Order) int64
}

// Total returns the order's price after the policy's discount.
func (o Order) Total(p DiscountPolicy) int64 {
	return o.Cents - p.Discount(o)
}
