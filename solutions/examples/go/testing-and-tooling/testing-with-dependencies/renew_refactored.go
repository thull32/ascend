package billing

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"
)

type Subscription struct {
	ID       string
	Customer string
	Cents    int64
	RenewsAt time.Time
}

var ErrNotFound = errors.New("not found")

// Charger is what Renewer needs from a payment provider: defined here, by
// the consumer, with the one method it calls.
type Charger interface {
	Charge(ctx context.Context, customer string, cents int64) (chargeID string, err error)
}

// Store is what Renewer needs from storage.
type Store interface {
	ListDue(ctx context.Context, at time.Time) ([]Subscription, error)
	Get(ctx context.Context, id string) (Subscription, error)
	Save(ctx context.Context, s Subscription) error
}

// Renewer charges every subscription that is due and moves it on a month.
// Its dependencies are fields, set by main and by tests.
type Renewer struct {
	Store    Store
	Payments Charger
	Now      func() time.Time
}

func (r *Renewer) RenewDue(ctx context.Context) (int, error) {
	due, err := r.Store.ListDue(ctx, r.Now())
	if err != nil {
		return 0, err
	}
	renewed := 0
	for _, s := range due {
		// Another replica may have renewed it since ListDue: read it again.
		cur, err := r.Store.Get(ctx, s.ID)
		if err != nil {
			return renewed, fmt.Errorf("renew %s: %w", s.ID, err)
		}
		if cur.RenewsAt.After(r.Now()) {
			continue
		}
		s = cur
		if _, err := r.Payments.Charge(ctx, s.Customer, s.Cents); err != nil {
			return renewed, fmt.Errorf("renew %s: %w", s.ID, err)
		}
		s.RenewsAt = s.RenewsAt.AddDate(0, 1, 0)
		if err := r.Store.Save(ctx, s); err != nil {
			return renewed, fmt.Errorf("renew %s: %w", s.ID, err)
		}
		renewed++
	}
	return renewed, nil
}

// memStore is a fake: a working Store that keeps its data in a map.
type memStore struct {
	mu   sync.Mutex
	subs map[string]Subscription
}

func newMemStore(subs ...Subscription) *memStore {
	m := &memStore{subs: make(map[string]Subscription)}
	for _, s := range subs {
		m.subs[s.ID] = s
	}
	return m
}

func (m *memStore) ListDue(_ context.Context, at time.Time) ([]Subscription, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	var due []Subscription
	for _, s := range m.subs {
		if !s.RenewsAt.After(at) {
			due = append(due, s)
		}
	}
	slices.SortFunc(due, func(a, b Subscription) int { return strings.Compare(a.ID, b.ID) })
	return due, nil
}

func (m *memStore) Get(_ context.Context, id string) (Subscription, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	s, ok := m.subs[id]
	if !ok {
		return Subscription{}, fmt.Errorf("subscription %q: %w", id, ErrNotFound)
	}
	return s, nil
}

func (m *memStore) Save(_ context.Context, s Subscription) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.subs[s.ID] = s
	return nil
}

// fakeCharger records charges and declines the customers listed in decline.
type fakeCharger struct {
	mu      sync.Mutex
	decline map[string]bool
	charged []string
}

func (f *fakeCharger) Charge(_ context.Context, customer string, cents int64) (string, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.decline[customer] {
		return "", errors.New("card declined")
	}
	f.charged = append(f.charged, fmt.Sprintf("%s:%d", customer, cents))
	return fmt.Sprintf("ch_%d", len(f.charged)), nil
}

func TestRenewDue(t *testing.T) {
	jan := time.Date(2026, 1, 15, 0, 0, 0, 0, time.UTC)
	store := newMemStore(
		Subscription{ID: "sub-1", Customer: "cus-1", Cents: 900, RenewsAt: jan},
		Subscription{ID: "sub-2", Customer: "cus-2", Cents: 900, RenewsAt: jan.AddDate(0, 0, 10)},
	)
	payments := &fakeCharger{}
	r := &Renewer{Store: store, Payments: payments, Now: func() time.Time { return jan }}

	n, err := r.RenewDue(t.Context())
	if err != nil || n != 1 {
		t.Fatalf("RenewDue() = %d, %v; want 1, nil", n, err)
	}
	if want := []string{"cus-1:900"}; !slices.Equal(payments.charged, want) {
		t.Errorf("charged %v, want %v", payments.charged, want)
	}
	got, err := store.Get(t.Context(), "sub-1")
	if err != nil {
		t.Fatal(err)
	}
	if want := jan.AddDate(0, 1, 0); !got.RenewsAt.Equal(want) {
		t.Errorf("sub-1 renews at %v, want %v", got.RenewsAt, want)
	}
}

// mockStore is what a mock generator produces, in miniature: each test
// scripts the calls it expects, in order, and any other call fails it.
type mockStore struct {
	t      *testing.T
	expect []string
	due    []Subscription
}

func newMockStore(t *testing.T, due []Subscription, expect ...string) *mockStore {
	m := &mockStore{t: t, due: due, expect: expect}
	t.Cleanup(func() {
		if len(m.expect) > 0 {
			t.Errorf("missing calls: %v", m.expect)
		}
	})
	return m
}

func (m *mockStore) called(call string) {
	m.t.Helper()
	if len(m.expect) == 0 || m.expect[0] != call {
		m.t.Fatalf("unexpected call %s; expected %v", call, m.expect)
	}
	m.expect = m.expect[1:]
}

func (m *mockStore) ListDue(context.Context, time.Time) ([]Subscription, error) {
	m.called("ListDue")
	return m.due, nil
}

func (m *mockStore) Get(_ context.Context, id string) (Subscription, error) {
	m.called("Get " + id)
	return m.due[0], nil
}

func (m *mockStore) Save(_ context.Context, s Subscription) error {
	m.called("Save " + s.ID)
	return nil
}

func TestRenewDueWithMock(t *testing.T) {
	jan := time.Date(2026, 1, 15, 0, 0, 0, 0, time.UTC)
	due := []Subscription{{ID: "sub-1", Customer: "cus-1", Cents: 900, RenewsAt: jan}}
	store := newMockStore(t, due, "ListDue", "Save sub-1")
	r := &Renewer{Store: store, Payments: &fakeCharger{}, Now: func() time.Time { return jan }}

	if n, err := r.RenewDue(t.Context()); err != nil || n != 1 {
		t.Fatalf("RenewDue() = %d, %v; want 1, nil", n, err)
	}
}
