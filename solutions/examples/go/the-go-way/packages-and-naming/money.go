// Package money represents amounts of money as integer minor units (cents)
// in a named currency, and parses and formats them.
package money

import (
	"errors"
	"fmt"
	"strconv"
	"strings"
)

// An Amount is a quantity of money in the minor unit of its currency.
// The zero Amount is zero in no currency, and adds to any currency.
type Amount struct {
	Cents    int64
	Currency string // ISO 4217 code, such as "EUR"
}

// ErrCurrencyMismatch is returned when amounts in different currencies are combined.
var ErrCurrencyMismatch = errors.New("money: currency mismatch")

// A ParseError reports a string that is not an amount.
type ParseError struct {
	Input string
	Err   error // the underlying cause, if any
}

// Error reports the input and why it is not an amount.
func (e *ParseError) Error() string {
	return fmt.Sprintf("money: cannot parse %q: %v", e.Input, e.Err)
}

// Unwrap returns the underlying cause.
func (e *ParseError) Unwrap() error { return e.Err }

// Parse parses an amount written as "EUR 12.34".
func Parse(s string) (Amount, error) {
	code, num, ok := strings.Cut(s, " ")
	units, cents, ok2 := strings.Cut(num, ".")
	if !ok || !ok2 || len(code) != 3 || len(cents) != 2 {
		return Amount{}, &ParseError{Input: s, Err: errors.New("want a form like \"EUR 12.34\"")}
	}
	n, err := strconv.ParseInt(units+cents, 10, 64)
	if err != nil {
		return Amount{}, &ParseError{Input: s, Err: err}
	}
	return Amount{Cents: n, Currency: code}, nil
}

// Add returns the sum of a and b, which must be in the same currency.
func (a Amount) Add(b Amount) (Amount, error) {
	switch {
	case a.Currency == "":
		a.Currency = b.Currency
	case b.Currency != "" && b.Currency != a.Currency:
		return Amount{}, fmt.Errorf("%w: %s and %s", ErrCurrencyMismatch, a.Currency, b.Currency)
	}
	return Amount{Cents: a.Cents + b.Cents, Currency: a.Currency}, nil
}

// String formats a as in "EUR 12.34".
func (a Amount) String() string {
	return fmt.Sprintf("%s %d.%02d", a.Currency, a.Cents/100, a.Cents%100)
}
