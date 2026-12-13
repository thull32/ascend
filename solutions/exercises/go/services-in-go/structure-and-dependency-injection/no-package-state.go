package exercise

import (
	"context"
	"encoding/json"
	"errors"
	"log/slog"
	"net/http"
)

// Order is an order as the API returns it.
type Order struct {
	ID       string `json:"id"`
	Customer string `json:"customer"`
	Cents    int    `json:"cents"`
}

// ErrNotFound is what an OrderStore returns for an unknown ID.
var ErrNotFound = errors.New("order not found")

// OrderStore is what the handlers need from storage.
type OrderStore interface {
	Get(ctx context.Context, id string) (Order, error)
	Create(ctx context.Context, customer string, cents int) (Order, error)
}

// NewServer returns the orders API. Everything the handlers use is an
// argument, so each server has its own.
func NewServer(logger *slog.Logger, store OrderStore) http.Handler {
	mux := http.NewServeMux()
	mux.Handle("GET /orders/{id}", handleGetOrder(logger, store))
	mux.Handle("POST /orders", handleCreateOrder(logger, store))
	return mux
}

func handleGetOrder(logger *slog.Logger, store OrderStore) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		o, err := store.Get(r.Context(), r.PathValue("id"))
		if errors.Is(err, ErrNotFound) {
			writeJSON(w, http.StatusNotFound, map[string]string{"error": "no such order"})
			return
		}
		if err != nil {
			logger.ErrorContext(r.Context(), "get order", "err", err)
			writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal error"})
			return
		}
		writeJSON(w, http.StatusOK, o)
	})
}

func handleCreateOrder(logger *slog.Logger, store OrderStore) http.Handler {
	type request struct {
		Customer string `json:"customer"`
		Cents    int    `json:"cents"`
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var in request
		if err := json.NewDecoder(r.Body).Decode(&in); err != nil || in.Customer == "" || in.Cents <= 0 {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "want a customer and a positive amount"})
			return
		}
		o, err := store.Create(r.Context(), in.Customer, in.Cents)
		if err != nil {
			logger.ErrorContext(r.Context(), "create order", "err", err)
			writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal error"})
			return
		}
		writeJSON(w, http.StatusCreated, o)
	})
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	json.NewEncoder(w).Encode(v)
}
