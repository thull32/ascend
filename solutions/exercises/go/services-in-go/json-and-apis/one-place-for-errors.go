package exercise

import (
	"encoding/json"
	"errors"
	"net/http"
)

var (
	ErrNotFound       = errors.New("order not found")
	ErrAlreadyShipped = errors.New("order already shipped")
)

// InvalidError reports a field the client sent with a bad value.
type InvalidError struct {
	Field  string
	Reason string
}

func (e *InvalidError) Error() string { return e.Field + ": " + e.Reason }

type Order struct {
	ID       string `json:"id"`
	Item     string `json:"item"`
	Quantity int    `json:"quantity"`
}

// Orders is the domain service behind the handlers.
type Orders interface {
	Get(id string) (Order, error)
	Cancel(id string) error
	Create(item string, quantity int) (Order, error)
}

// Logf records an internal error. The service sets it to its logger.
var Logf = func(format string, args ...any) {}

type errorBody struct {
	Code    string `json:"code"`
	Message string `json:"message"`
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	json.NewEncoder(w).Encode(v)
}

// badRequest is an error whose message is safe to send to the client.
type badRequest string

func (e badRequest) Error() string { return string(e) }

// writeError is the one place an error becomes a response.
func writeError(w http.ResponseWriter, r *http.Request, err error) {
	var bad badRequest
	var invalid *InvalidError
	switch {
	case errors.As(err, &bad):
		writeJSON(w, http.StatusBadRequest, errorBody{"bad_request", bad.Error()})
	case errors.As(err, &invalid):
		writeJSON(w, http.StatusUnprocessableEntity, errorBody{"invalid", invalid.Error()})
	case errors.Is(err, ErrNotFound):
		writeJSON(w, http.StatusNotFound, errorBody{"not_found", "order not found"})
	case errors.Is(err, ErrAlreadyShipped):
		writeJSON(w, http.StatusConflict, errorBody{"already_shipped", "order already shipped"})
	default:
		Logf("%s %s: %v", r.Method, r.URL.Path, err)
		writeJSON(w, http.StatusInternalServerError, errorBody{"internal", "internal error"})
	}
}

// apiFunc is a handler that returns its error instead of writing it.
type apiFunc func(w http.ResponseWriter, r *http.Request) error

func (f apiFunc) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if err := f(w, r); err != nil {
		writeError(w, r, err)
	}
}

func getOrder(orders Orders) apiFunc {
	return func(w http.ResponseWriter, r *http.Request) error {
		o, err := orders.Get(r.PathValue("id"))
		if err != nil {
			return err
		}
		writeJSON(w, http.StatusOK, o)
		return nil
	}
}

func cancelOrder(orders Orders) apiFunc {
	return func(w http.ResponseWriter, r *http.Request) error {
		if err := orders.Cancel(r.PathValue("id")); err != nil {
			return err
		}
		w.WriteHeader(http.StatusNoContent)
		return nil
	}
}

func createOrder(orders Orders) apiFunc {
	return func(w http.ResponseWriter, r *http.Request) error {
		var req struct {
			Item     string `json:"item"`
			Quantity int    `json:"quantity"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			return badRequest("body must be a JSON object")
		}
		o, err := orders.Create(req.Item, req.Quantity)
		if err != nil {
			return err
		}
		writeJSON(w, http.StatusCreated, o)
		return nil
	}
}

// Routes returns the service's routes.
func Routes(orders Orders) http.Handler {
	mux := http.NewServeMux()
	mux.Handle("GET /orders/{id}", getOrder(orders))
	mux.Handle("POST /orders/{id}/cancel", cancelOrder(orders))
	mux.Handle("POST /orders", createOrder(orders))
	return mux
}
