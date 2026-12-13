// Command idiom is the lesson's accounts module as a Go engineer writes it
// (package accounts in real life). main runs the same scenario as port.go
// and measures the same two paths.
package main

import (
	"errors"
	"fmt"
	"slices"
	"testing"
)

// ErrNotFound is returned, wrapped, when no account has the requested ID.
var ErrNotFound = errors.New("account not found")

// A Plan is what an account pays per seat each month.
type Plan struct {
	Name         string
	CentsPerSeat int
}

var (
	Free = Plan{Name: "free", CentsPerSeat: 0}
	Team = Plan{Name: "team", CentsPerSeat: 1200}
)

// An Account is one customer's subscription.
type Account struct {
	ID     string
	Email  string
	Active bool
	Plan   Plan
	Seats  int
}

// MonthlyFeeCents is what the account is billed each month.
func (a *Account) MonthlyFeeCents() int {
	return a.Plan.CentsPerSeat * a.Seats
}

// A Store holds accounts in memory, keyed by ID.
type Store struct {
	accounts map[string]*Account
}

func NewStore() *Store {
	return &Store{accounts: make(map[string]*Account)}
}

// Add stores a, replacing any account with the same ID.
func (s *Store) Add(a *Account) {
	s.accounts[a.ID] = a
}

// Account returns the account with the given ID.
func (s *Store) Account(id string) (*Account, error) {
	a, ok := s.accounts[id]
	if !ok {
		return nil, fmt.Errorf("account %q: %w", id, ErrNotFound)
	}
	return a, nil
}

// Deactivate marks the account with the given ID inactive.
func (s *Store) Deactivate(id string) error {
	a, err := s.Account(id)
	if err != nil {
		return err
	}
	a.Active = false
	return nil
}

// MonthlyRevenueCents is what the active accounts are billed each month.
func (s *Store) MonthlyRevenueCents() int {
	total := 0
	for _, a := range s.accounts {
		if a.Active {
			total += a.MonthlyFeeCents()
		}
	}
	return total
}

// ActiveEmails returns the active accounts' addresses, sorted.
func (s *Store) ActiveEmails() []string {
	var emails []string
	for _, a := range s.accounts {
		if a.Active {
			emails = append(emails, a.Email)
		}
	}
	slices.Sort(emails)
	return emails
}

func main() {
	s := NewStore()
	for i := range 1000 {
		a := &Account{
			ID:     fmt.Sprintf("acct-%04d", i),
			Email:  fmt.Sprintf("user%04d@example.com", i),
			Active: true,
			Plan:   Free,
			Seats:  1,
		}
		if i%2 == 1 {
			a.Plan, a.Seats = Team, 1+i%10
		}
		s.Add(a)
	}
	fmt.Println("deactivate acct-0001:", s.Deactivate("acct-0001"))
	err := s.Deactivate("missing")
	fmt.Println("deactivate missing:  ", err, errors.Is(err, ErrNotFound))
	fmt.Println("revenue:", s.MonthlyRevenueCents(), "active:", len(s.ActiveEmails()))

	revenue := testing.Benchmark(func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			s.MonthlyRevenueCents()
		}
	})
	miss := testing.Benchmark(func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			_ = s.Deactivate("missing")
		}
	})
	fmt.Printf("MonthlyRevenueCents: %6.0f ns/op %3d allocs/op\n", float64(revenue.NsPerOp()), revenue.AllocsPerOp())
	fmt.Printf("Deactivate (miss):   %6.0f ns/op %3d allocs/op\n", float64(miss.NsPerOp()), miss.AllocsPerOp())
}
