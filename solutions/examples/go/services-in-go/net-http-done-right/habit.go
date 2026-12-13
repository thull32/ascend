// Command habit is the opening example: a Flask route transliterated to Go
// with a prefix match, a method if-chain and the package-level DefaultServeMux.
// main sends it a handful of requests through httptest and prints what came back.
package main

import (
	"fmt"
	"log"
	"net/http"
	"net/http/httptest"
	_ "net/http/pprof" // imported by a dependency, or "just for debugging"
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

var store = &Store{users: map[string]string{"42": "Ada"}}

func serve() {
	http.HandleFunc("/users/", userHandler)
	log.Fatal(http.ListenAndServe(":8080", nil))
}

func userHandler(w http.ResponseWriter, r *http.Request) {
	id := strings.TrimPrefix(r.URL.Path, "/users/")
	if r.Method == "GET" {
		name, ok := store.Get(id)
		if !ok {
			http.Error(w, "no user "+id, 404)
			return
		}
		fmt.Fprintf(w, "%s\n", name)
	} else if r.Method == "DELETE" {
		store.Delete(id)
		w.WriteHeader(204)
	}
}

func main() {
	_ = serve // the real program calls serve(); main exercises the same mux in memory
	http.HandleFunc("/users/", userHandler)
	for _, req := range []string{
		"GET /users/42",
		"PUT /users/42",
		"GET /users/42/orders",
		"GET /debug/pprof/cmdline",
	} {
		method, path, _ := strings.Cut(req, " ")
		rec := httptest.NewRecorder()
		http.DefaultServeMux.ServeHTTP(rec, httptest.NewRequest(method, path, nil))
		body := strings.TrimSpace(rec.Body.String())
		if len(body) > 40 {
			body = body[:40] + "…"
		}
		fmt.Printf("%-26s -> %d %q\n", req, rec.Code, body)
	}
}
