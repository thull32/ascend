// Command patch_habit is the opening example: a PATCH handler ported from a
// pydantic model to a plain struct. main sends it five bodies and prints the
// response and the stored user after each.
package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
)

type User struct {
	Name  string `json:"name"`
	Email string `json:"email"`
	Age   int    `json:"age"`
}

type Store struct {
	mu    sync.Mutex
	users map[string]User
}

func (s *Store) Get(id string) User {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.users[id]
}

func (s *Store) Put(id string, u User) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.users[id] = u
}

type UpdateUser struct {
	Name  string `json:"name"`
	Email string `json:"email"`
	Age   int    `json:"age"`
}

func updateUser(store *Store) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		var req UpdateUser
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		id := r.PathValue("id")
		u := store.Get(id)
		u.Name, u.Email, u.Age = req.Name, req.Email, req.Age
		store.Put(id, u)
		json.NewEncoder(w).Encode(u)
	}
}

func main() {
	for _, body := range []string{
		`{"age": 37}`,
		`{"agee": 37}`,
		`{"NAME": "Ada", "nAmE": "Mallory"}`,
		`{"age": 37}{"name": "ignored"}`,
		`{"age": "37"}`,
	} {
		store := &Store{users: map[string]User{"7": {Name: "Ada", Email: "ada@example.com", Age: 36}}}
		mux := http.NewServeMux()
		mux.HandleFunc("PATCH /users/{id}", updateUser(store))
		rec := httptest.NewRecorder()
		mux.ServeHTTP(rec, httptest.NewRequest("PATCH", "/users/7", strings.NewReader(body)))
		fmt.Printf("%-36s -> %d %s", body, rec.Code, rec.Body.String())
	}
}
