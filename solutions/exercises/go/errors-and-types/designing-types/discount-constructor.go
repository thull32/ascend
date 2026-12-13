package exercise

import (
	"errors"
	"fmt"
	"strings"
	"time"
)

// Discount is a promotional code worth a percentage off until it expires.
// Outside this package, NewDiscount is the only way to make one other than
// the zero Discount, which Apply refuses.
type Discount struct {
	code    string
	percent int
	expires time.Time
}

// NewDiscount makes a discount. The code is trimmed and upper-cased. It is
// the only place a discount is checked.
func NewDiscount(code string, percent int, expires time.Time) (Discount, error) {
	code = strings.ToUpper(strings.TrimSpace(code))
	if code == "" {
		return Discount{}, errors.New("discount code is empty")
	}
	for _, r := range code {
		if (r < 'A' || r > 'Z') && (r < '0' || r > '9') {
			return Discount{}, fmt.Errorf("discount code %q: only letters and digits are allowed", code)
		}
	}
	if percent < 1 || percent > 100 {
		return Discount{}, fmt.Errorf("discount %s: %d%% is not between 1%% and 100%%", code, percent)
	}
	if expires.IsZero() {
		return Discount{}, fmt.Errorf("discount %s has no expiry date", code)
	}
	return Discount{code: code, percent: percent, expires: expires}, nil
}

// IsZero reports whether d is the zero Discount, which was not made by NewDiscount.
func (d Discount) IsZero() bool { return d.code == "" }

// Apply returns the price in cents after the discount, at time now.
func (d Discount) Apply(cents int64, now time.Time) (int64, error) {
	if d.IsZero() {
		return 0, errors.New("the zero Discount is not a discount; make one with NewDiscount")
	}
	if !now.Before(d.expires) {
		return 0, fmt.Errorf("discount %s expired on %s", d.code, d.expires.Format(time.DateOnly))
	}
	return cents - cents*int64(d.percent)/100, nil
}

// String describes the discount for a receipt.
func (d Discount) String() string {
	if d.IsZero() {
		return "no discount"
	}
	return fmt.Sprintf("%s (%d%% off until %s)", d.code, d.percent, d.expires.Format(time.DateOnly))
}
