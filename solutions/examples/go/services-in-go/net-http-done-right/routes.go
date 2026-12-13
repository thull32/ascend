// Command routes is the habit's routes rewritten with Go 1.22 patterns on a
// ServeMux of the service's own. main sends the same requests and a few more
// through it and prints status, Allow header and body, then shows that two
// conflicting patterns panic at registration.
package main

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
)

type Store struct {
	mu    sync.Mutex
	users map[string]string
}

func (s *Store) Get(id string) (string, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	name, ok := s.users[id]
	return name, ok
}

func (s *Store) Delete(id string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.users, id)
}

// routes is the one place every route of the service is listed.
func routes(store *Store) *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /users/{id}", getUser(store))
	mux.HandleFunc("DELETE /users/{id}", deleteUser(store))
	mux.HandleFunc("GET /users/me", getMe)
	mux.HandleFunc("GET /files/{path...}", getFile)
	mux.HandleFunc("GET /{$}", home)
	return mux
}

func getUser(store *Store) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		id := r.PathValue("id")
		name, ok := store.Get(id)
		if !ok {
			http.Error(w, "no user "+id, http.StatusNotFound)
			return
		}
		fmt.Fprintln(w, name)
	}
}

func deleteUser(store *Store) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		store.Delete(r.PathValue("id"))
		w.WriteHeader(http.StatusNoContent)
	}
}

func getMe(w http.ResponseWriter, r *http.Request) { fmt.Fprintln(w, "the signed-in user") }

func getFile(w http.ResponseWriter, r *http.Request) { fmt.Fprintln(w, "file", r.PathValue("path")) }

func home(w http.ResponseWriter, r *http.Request) { fmt.Fprintln(w, "home") }

func main() {
	mux := routes(&Store{users: map[string]string{"42": "Ada"}})
	for _, req := range []string{
		"GET /users/42",
		"PUT /users/42",
		"GET /users/42/orders",
		"GET /users/me",
		"GET /files/docs/a/b.txt",
		"GET /",
		"GET /nope",
		"GET /debug/pprof/cmdline",
	} {
		method, path, _ := strings.Cut(req, " ")
		rec := httptest.NewRecorder()
		mux.ServeHTTP(rec, httptest.NewRequest(method, path, nil))
		allow := ""
		if a := rec.Header().Get("Allow"); a != "" {
			allow = " Allow: " + a
		}
		fmt.Printf("%-26s -> %d%s %q\n", req, rec.Code, allow, strings.TrimSpace(rec.Body.String()))
	}

	defer func() { fmt.Println("panic:", recover()) }()
	conflict := http.NewServeMux()
	conflict.HandleFunc("GET /posts/{id}", home)
	conflict.HandleFunc("/{resource}/latest", home)
}
