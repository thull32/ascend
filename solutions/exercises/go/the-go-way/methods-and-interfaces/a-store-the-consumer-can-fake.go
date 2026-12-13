package exercise

import (
	"errors"
	"fmt"
	"maps"
	"slices"
)

// ErrNotFound is returned, wrapped, when no user has the requested ID.
var ErrNotFound = errors.New("user not found")

// A User is an account holder.
type User struct {
	ID   string
	Name string
}

// A Store holds users in memory, keyed by ID.
type Store struct {
	users map[string]User
}

// NewStore returns an empty Store.
func NewStore() *Store {
	return &Store{users: make(map[string]User)}
}

// Put stores u under id, replacing any user stored there.
func (s *Store) Put(id string, u User) { s.users[id] = u }

// Get returns the user stored under id.
func (s *Store) Get(id string) (User, error) {
	u, ok := s.users[id]
	if !ok {
		return User{}, fmt.Errorf("%q: %w", id, ErrNotFound)
	}
	return u, nil
}

// Delete removes the user stored under id, if any.
func (s *Store) Delete(id string) { delete(s.users, id) }

// IDs returns every stored ID, sorted.
func (s *Store) IDs() []string { return slices.Sorted(maps.Keys(s.users)) }

// Len reports how many users are stored.
func (s *Store) Len() int { return len(s.users) }

// A userGetter is what Greeting needs from a store.
type userGetter interface {
	Get(id string) (User, error)
}

// Greeting returns the greeting for the user with the given ID.
func Greeting(users userGetter, id string) (string, error) {
	u, err := users.Get(id)
	if err != nil {
		return "", err
	}
	return "Hello, " + u.Name, nil
}
