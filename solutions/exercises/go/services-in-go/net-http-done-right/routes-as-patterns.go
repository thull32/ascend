package exercise

import (
	"fmt"
	"net/http"
	"strconv"
	"sync"
)

// Store holds orders in memory.
type Store struct {
	mu     sync.Mutex
	orders map[int]string
	next   int
}

func NewStore() *Store { return &Store{orders: map[int]string{}, next: 1} }

func (s *Store) Add(item string) int {
	s.mu.Lock()
	defer s.mu.Unlock()
	id := s.next
	s.next++
	s.orders[id] = item
	return id
}

func (s *Store) Get(id int) (string, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	item, ok := s.orders[id]
	return item, ok
}

func (s *Store) Delete(id int) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.orders, id)
}

// NewRouter returns the service's routes.
func NewRouter(s *Store) http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /{$}", banner)
	mux.HandleFunc("POST /orders", createOrder(s))
	mux.HandleFunc("GET /orders/{id}", getOrder(s))
	mux.HandleFunc("DELETE /orders/{id}", deleteOrder(s))
	return mux
}

func banner(w http.ResponseWriter, r *http.Request) {
	fmt.Fprintln(w, "orders service")
}

func createOrder(s *Store) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		id := s.Add(r.FormValue("item"))
		w.Header().Set("Location", "/orders/"+strconv.Itoa(id))
		w.WriteHeader(http.StatusCreated)
	}
}

func getOrder(s *Store) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		id, err := strconv.Atoi(r.PathValue("id"))
		if err != nil {
			http.NotFound(w, r)
			return
		}
		item, ok := s.Get(id)
		if !ok {
			http.NotFound(w, r)
			return
		}
		fmt.Fprintln(w, item)
	}
}

func deleteOrder(s *Store) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		id, err := strconv.Atoi(r.PathValue("id"))
		if err != nil {
			http.NotFound(w, r)
			return
		}
		s.Delete(id)
		w.WriteHeader(http.StatusNoContent)
	}
}
