package exercise

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"slices"
	"sync"
)

// ErrNotFound and ErrDuplicate are the errors the Postgres store returns
// (wrapped) for a missing ID and for a unique-constraint violation.
var (
	ErrNotFound  = errors.New("not found")
	ErrDuplicate = errors.New("already exists")
)

// User is a row of the users table. ID and Email are each unique.
type User struct {
	ID    string
	Email string
	Roles []string
}

// Store is the interface the service depends on. The production
// implementation runs SQL against Postgres; FakeStore must behave the same.
type Store interface {
	Create(ctx context.Context, u User) error         // ErrDuplicate if the ID or the email is taken
	Get(ctx context.Context, id string) (User, error) // ErrNotFound if there is no such user
	Update(ctx context.Context, u User) error         // ErrNotFound if missing; ErrDuplicate if the new email is taken
	Delete(ctx context.Context, id string) error      // ErrNotFound if there is no such user
	List(ctx context.Context) ([]User, error)         // every user, ordered by ID
}

// FakeStore is an in-memory Store for tests of code that depends on Store.
// It enforces the same constraints as the table and hands out copies, as a
// database does. It is safe for concurrent use.
type FakeStore struct {
	mu    sync.Mutex
	users map[string]User
}

func NewFakeStore() *FakeStore {
	return &FakeStore{users: make(map[string]User)}
}

// clone copies u so that the caller and the store never share a slice.
func clone(u User) User {
	u.Roles = slices.Clone(u.Roles)
	return u
}

// emailTaken reports whether a user other than id has email. f.mu is held.
func (f *FakeStore) emailTaken(email, id string) bool {
	for _, u := range f.users {
		if u.Email == email && u.ID != id {
			return true
		}
	}
	return false
}

func (f *FakeStore) Create(ctx context.Context, u User) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if _, ok := f.users[u.ID]; ok {
		return fmt.Errorf("user %q: %w", u.ID, ErrDuplicate)
	}
	if f.emailTaken(u.Email, u.ID) {
		return fmt.Errorf("email %q: %w", u.Email, ErrDuplicate)
	}
	f.users[u.ID] = clone(u)
	return nil
}

func (f *FakeStore) Get(ctx context.Context, id string) (User, error) {
	if err := ctx.Err(); err != nil {
		return User{}, err
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	u, ok := f.users[id]
	if !ok {
		return User{}, fmt.Errorf("user %q: %w", id, ErrNotFound)
	}
	return clone(u), nil
}

func (f *FakeStore) Update(ctx context.Context, u User) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if _, ok := f.users[u.ID]; !ok {
		return fmt.Errorf("user %q: %w", u.ID, ErrNotFound)
	}
	if f.emailTaken(u.Email, u.ID) {
		return fmt.Errorf("email %q: %w", u.Email, ErrDuplicate)
	}
	f.users[u.ID] = clone(u)
	return nil
}

func (f *FakeStore) Delete(ctx context.Context, id string) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if _, ok := f.users[id]; !ok {
		return fmt.Errorf("user %q: %w", id, ErrNotFound)
	}
	delete(f.users, id)
	return nil
}

func (f *FakeStore) List(ctx context.Context) ([]User, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	out := make([]User, 0, len(f.users))
	for _, u := range f.users {
		out = append(out, clone(u))
	}
	slices.SortFunc(out, func(a, b User) int { return cmp.Compare(a.ID, b.ID) })
	return out, nil
}
