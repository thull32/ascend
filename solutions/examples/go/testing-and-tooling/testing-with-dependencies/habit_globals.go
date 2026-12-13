package billing

import (
	"context"
	"testing"
	"time"
)

type Subscription struct {
	ID       string
	Customer string
	Cents    int64
	RenewsAt time.Time
}

// Package-level seams, swapped by tests the way mock.patch swaps attributes.
var (
	now    = time.Now
	charge = chargeCard // calls the payment provider over the network
)

func chargeCard(ctx context.Context, customer string, cents int64) error {
	panic("network call in a test")
}

// Renew charges for a subscription that is due and moves it on a month.
func Renew(ctx context.Context, s *Subscription) error {
	if now().Before(s.RenewsAt) {
		return nil
	}
	if err := charge(ctx, s.Customer, s.Cents); err != nil {
		return err
	}
	s.RenewsAt = s.RenewsAt.AddDate(0, 1, 0)
	return nil
}

func TestRenew(t *testing.T) {
	due := time.Date(2026, 3, 1, 0, 0, 0, 0, time.UTC)
	for _, tc := range []struct {
		name    string
		today   time.Time
		charged bool
	}{
		{"due", due, true},
		{"not yet due", due.AddDate(0, 0, -1), false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			now = func() time.Time { return tc.today }
			var charged bool
			charge = func(context.Context, string, int64) error { charged = true; return nil }
			if err := Renew(t.Context(), &Subscription{RenewsAt: due}); err != nil {
				t.Fatal(err)
			}
			if charged != tc.charged {
				t.Errorf("Renew on %s: charged = %t, want %t", tc.today.Format(time.DateOnly), charged, tc.charged)
			}
		})
	}
}
