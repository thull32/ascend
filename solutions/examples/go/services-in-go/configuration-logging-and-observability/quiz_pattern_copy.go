package main

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
)

type ctxKey struct{}

func main() {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /orders/{id}", func(w http.ResponseWriter, r *http.Request) {})

	withID := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mux.ServeHTTP(w, r.WithContext(context.WithValue(r.Context(), ctxKey{}, "req-1")))
	})
	metrics := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		withID.ServeHTTP(w, r)
		fmt.Printf("route=%q\n", r.Pattern)
	})

	metrics.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest("GET", "/orders/A-1", nil))
}
