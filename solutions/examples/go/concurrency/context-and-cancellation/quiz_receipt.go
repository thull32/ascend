package main

import (
	"context"
	"net/http"
)

type Order struct{ ID string }

type Store struct{}

func (s *Store) Place(ctx context.Context, r *http.Request) (Order, error) { return Order{}, ctx.Err() }

func (s *Store) SendReceipt(ctx context.Context, o Order) error { return ctx.Err() }

func (s *Store) handleCheckout(w http.ResponseWriter, r *http.Request) {
	order, err := s.Place(r.Context(), r)
	if err != nil {
		http.Error(w, "checkout failed", http.StatusInternalServerError)
		return
	}
	go s.SendReceipt(r.Context(), order) // takes about 200ms
	w.WriteHeader(http.StatusCreated)
}

func main() {
	_ = (&Store{}).handleCheckout
}
