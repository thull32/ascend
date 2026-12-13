package exercise

import (
	"encoding/json"
	"fmt"
)

// Status is where an order is in its life. The zero value means "not set"
// and is never produced by decoding.
type Status int

const (
	StatusUnknown Status = iota
	StatusPending
	StatusPaid
	StatusShipped
	StatusCancelled
)

var statusNames = [...]string{
	StatusUnknown:   "unknown",
	StatusPending:   "pending",
	StatusPaid:      "paid",
	StatusShipped:   "shipped",
	StatusCancelled: "cancelled",
}

func (s Status) String() string {
	if s < 0 || int(s) >= len(statusNames) {
		return fmt.Sprintf("Status(%d)", int(s))
	}
	return statusNames[s]
}

// ParseStatus is the one place where text becomes a Status.
func ParseStatus(name string) (Status, error) {
	for s := StatusPending; s <= StatusCancelled; s++ {
		if statusNames[s] == name {
			return s, nil
		}
	}
	return StatusUnknown, fmt.Errorf("unknown order status %q", name)
}

// MarshalText writes the status's name and refuses anything that is not a status.
func (s Status) MarshalText() ([]byte, error) {
	if s < StatusPending || s > StatusCancelled {
		return nil, fmt.Errorf("invalid order status %v", s)
	}
	return []byte(statusNames[s]), nil
}

// UnmarshalText accepts only the name of a status.
func (s *Status) UnmarshalText(text []byte) error {
	parsed, err := ParseStatus(string(text))
	if err != nil {
		return err
	}
	*s = parsed
	return nil
}

// Order is one order as the orders API sends it.
type Order struct {
	ID     int64  `json:"id"`
	Status Status `json:"status"`
	Total  int64  `json:"total_cents"`
}

// DecodeOrder parses one order from the orders API.
func DecodeOrder(data []byte) (Order, error) {
	var o Order
	if err := json.Unmarshal(data, &o); err != nil {
		return Order{}, err
	}
	if o.Status == StatusUnknown { // UnmarshalText never runs for a missing field
		return Order{}, fmt.Errorf("order %d has no status", o.ID)
	}
	return o, nil
}

// Refundable reports whether the customer can get their money back: the
// order has been paid, or it has been cancelled.
func Refundable(o Order) bool {
	switch o.Status {
	case StatusPaid, StatusCancelled:
		return true
	case StatusPending, StatusShipped:
		return false
	default:
		panic(fmt.Sprintf("Refundable: unexpected order status %v", o.Status))
	}
}
