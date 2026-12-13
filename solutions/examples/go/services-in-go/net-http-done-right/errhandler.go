// Command errhandler shows the handler-returns-error adapter: handlers return
// an error, and one ServeHTTP method turns every error into a response.
package main

import (
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
)

var ErrNotFound = errors.New("not found")

// apiFunc is a handler that reports failure by returning it.
type apiFunc func(w http.ResponseWriter, r *http.Request) error

// ServeHTTP makes apiFunc an http.Handler, so it registers on any mux and
// composes with any middleware. It is the one place a returned error becomes
// a response.
func (f apiFunc) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	err := f(w, r)
	if err == nil {
		return
	}
	switch {
	case errors.Is(err, ErrNotFound):
		http.Error(w, "not found", http.StatusNotFound)
	default:
		slog.Error("request failed", "path", r.URL.Path, "err", err)
		http.Error(w, "internal error", http.StatusInternalServerError)
	}
}

func getOrder(w http.ResponseWriter, r *http.Request) error {
	id := r.PathValue("id")
	if id != "1" {
		return fmt.Errorf("order %s: %w", id, ErrNotFound)
	}
	_, err := fmt.Fprintln(w, "order 1")
	return err
}

func main() {
	slog.SetDefault(slog.New(slog.NewTextHandler(os.Stdout, nil)))
	mux := http.NewServeMux()
	mux.Handle("GET /orders/{id}", apiFunc(getOrder))
	for _, path := range []string{"/orders/1", "/orders/2"} {
		rec := httptest.NewRecorder()
		mux.ServeHTTP(rec, httptest.NewRequest("GET", path, nil))
		fmt.Printf("GET %s -> %d %q\n", path, rec.Code, rec.Body.String())
	}
}
