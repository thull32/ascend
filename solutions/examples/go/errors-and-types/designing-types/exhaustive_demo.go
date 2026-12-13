// aux: the input of the lesson's exhaustive transcript: a status and a payment method added after the switches were written
// Package shop is status.go and payment.go six months later: StatusReturned and
// Wallet have been added, and the switches written before them were not updated.
package shop

import "fmt"

type Status int

const (
	StatusUnknown Status = iota
	StatusPending
	StatusPaid
	StatusShipped
	StatusCancelled
	StatusReturned // added later
)

// Refundable reports whether an order in this status can be refunded.
func (s Status) Refundable() bool {
	switch s {
	case StatusPaid, StatusCancelled:
		return true
	case StatusPending, StatusShipped:
		return false
	default:
		panic(fmt.Sprintf("Refundable: unexpected order status %d", s))
	}
}

type Method interface{ isMethod() }

type Card struct{ Last4 string }

type Voucher struct{ Code string }

type Wallet struct{ Provider string } // added later

func (Card) isMethod()    {}
func (Voucher) isMethod() {}
func (Wallet) isMethod()  {}

// Describe names the payment method for a receipt.
func Describe(m Method) (string, error) {
	switch m := m.(type) {
	case Card:
		return "card ending " + m.Last4, nil
	case Voucher:
		return "voucher " + m.Code, nil
	default:
		return "", fmt.Errorf("unexpected payment method %T", m)
	}
}
