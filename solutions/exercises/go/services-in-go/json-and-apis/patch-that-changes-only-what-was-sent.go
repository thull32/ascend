package exercise

import (
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"sync"
)

// MaxBodyBytes is the largest request body UpdateUser accepts.
const MaxBodyBytes = 1 << 10

type User struct {
	Name  string `json:"name"`
	Email string `json:"email"`
	Age   int    `json:"age"`
}

// Store holds users in memory.
type Store struct {
	mu    sync.Mutex
	users map[string]User
}

func NewStore(users map[string]User) *Store { return &Store{users: users} }

func (s *Store) Get(id string) (User, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	u, ok := s.users[id]
	return u, ok
}

func (s *Store) Put(id string, u User) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.users[id] = u
}

// UserPatch is the body of PATCH /users/{id}. Every field is optional, and
// only the fields present in the body change: a nil field was absent.
type UserPatch struct {
	Name  *string `json:"name"`
	Email *string `json:"email"`
	Age   *int    `json:"age"`
}

// Apply changes the fields of u that p sets.
func (p UserPatch) Apply(u User) User {
	if p.Name != nil {
		u.Name = *p.Name
	}
	if p.Email != nil {
		u.Email = *p.Email
	}
	if p.Age != nil {
		u.Age = *p.Age
	}
	return u
}

// decodeStrict decodes exactly one JSON object with no unknown fields from
// r's body, reading at most MaxBodyBytes. It returns the status to answer
// with when it fails.
func decodeStrict(w http.ResponseWriter, r *http.Request, dst any) (int, error) {
	dec := json.NewDecoder(http.MaxBytesReader(w, r.Body, MaxBodyBytes))
	dec.DisallowUnknownFields()
	err := dec.Decode(dst)
	if err == nil && dec.Decode(&struct{}{}) != io.EOF {
		err = errors.New("trailing data")
	}
	if err == nil {
		return 0, nil
	}
	var tooBig *http.MaxBytesError
	if errors.As(err, &tooBig) {
		return http.StatusRequestEntityTooLarge, err
	}
	return http.StatusBadRequest, err
}

// UpdateUser handles PATCH /users/{id}.
func UpdateUser(s *Store) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		id := r.PathValue("id")
		u, ok := s.Get(id)
		if !ok {
			http.Error(w, "no such user", http.StatusNotFound)
			return
		}
		var p UserPatch
		if status, err := decodeStrict(w, r, &p); err != nil {
			msg := "body must be one JSON object with the fields name, email and age"
			if status == http.StatusRequestEntityTooLarge {
				msg = "body too large"
			}
			http.Error(w, msg, status)
			return
		}
		u = p.Apply(u)
		s.Put(id, u)
		w.Header().Set("Content-Type", "application/json")
		json.NewEncoder(w).Encode(u)
	}
}
