package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"time"
)

// Order is ported from a Python dataclass.
type Order struct {
	ID        int64
	Status    string // "pending", "paid", "shipped" or "cancelled"
	Email     string
	Total     float64
	Shipped   bool
	ShippedAt *time.Time
	Meta      map[string]any
}

// Validate checks the order. Call it before saving.
func (o *Order) Validate() error {
	if o.Email == "" {
		return errors.New("email is required")
	}
	if o.Shipped && o.ShippedAt == nil {
		return errors.New("shipped order without a ship date")
	}
	return nil
}

// Refundable reports whether the customer can get their money back.
func Refundable(o Order) bool {
	return o.Status == "paid" || o.Status == "canceled"
}

func main() {
	var o Order
	err := json.Unmarshal([]byte(`{"ID": 42, "Status": "cancelled", "Total": 0.1}`), &o)
	o.Total += 0.2 // a second line item
	fmt.Println("decoded:", err, "refundable:", Refundable(o), "total:", o.Total)
	err = json.Unmarshal([]byte(`{"ID": 43, "Status": "shiped"}`), &o)
	fmt.Println("decoded:", err, "status:", o.Status)
}
