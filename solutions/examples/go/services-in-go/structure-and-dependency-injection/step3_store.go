// Command step3_store is step2_server.go after the third step: the SQL has
// moved into a Postgres type (package store), and the handlers and the
// expiry loop each depend on a small interface that names what they call.
// run is unchanged from step 2 apart from building the store; step 4 gives
// the goroutines owners and a shutdown.
package main

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"os"
	"strconv"
	"time"

	_ "github.com/jackc/pgx/v5/stdlib"
)

// ---- package order ----

// Order is an order as the business sees it.
type Order struct {
	ID       int64     `json:"id"`
	Customer string    `json:"customer"`
	Cents    int       `json:"cents"`
	Status   string    `json:"status"`
	Created  time.Time `json:"created"`
}

// ErrNotFound reports that no order has the requested ID.
var ErrNotFound = errors.New("order not found")

// ---- package store ----

// Postgres keeps orders in PostgreSQL.
type Postgres struct {
	db *sql.DB
}

func NewPostgres(db *sql.DB) *Postgres {
	return &Postgres{db: db}
}

func (s *Postgres) Create(ctx context.Context, customer string, cents int) (Order, error) {
	o := Order{Customer: customer, Cents: cents, Status: "pending"}
	err := s.db.QueryRowContext(ctx,
		`INSERT INTO orders (customer, cents, status) VALUES ($1, $2, $3) RETURNING id, created`,
		o.Customer, o.Cents, o.Status).Scan(&o.ID, &o.Created)
	if err != nil {
		return Order{}, fmt.Errorf("insert order: %w", err)
	}
	return o, nil
}

func (s *Postgres) Get(ctx context.Context, id int64) (Order, error) {
	var o Order
	err := s.db.QueryRowContext(ctx,
		`SELECT id, customer, cents, status, created FROM orders WHERE id = $1`, id).
		Scan(&o.ID, &o.Customer, &o.Cents, &o.Status, &o.Created)
	if errors.Is(err, sql.ErrNoRows) {
		return Order{}, ErrNotFound
	}
	if err != nil {
		return Order{}, fmt.Errorf("select order %d: %w", id, err)
	}
	return o, nil
}

func (s *Postgres) ExpirePending(ctx context.Context, createdBefore time.Time) (int64, error) {
	res, err := s.db.ExecContext(ctx,
		`UPDATE orders SET status = 'expired' WHERE status = 'pending' AND created < $1`, createdBefore)
	if err != nil {
		return 0, fmt.Errorf("expire orders: %w", err)
	}
	return res.RowsAffected()
}

// ---- package httpapi ----

// OrderStore is what the handlers need from storage, and no more.
type OrderStore interface {
	Create(ctx context.Context, customer string, cents int) (Order, error)
	Get(ctx context.Context, id int64) (Order, error)
}

// NewServer returns the service's HTTP handler. Every dependency is an
// argument; nothing is read from package state.
func NewServer(logger *slog.Logger, orders OrderStore) http.Handler {
	mux := http.NewServeMux()
	addRoutes(mux, logger, orders)
	return logRequests(logger, mux)
}

// addRoutes is the one place that lists the API.
func addRoutes(mux *http.ServeMux, logger *slog.Logger, orders OrderStore) {
	mux.Handle("POST /orders", handleCreateOrder(logger, orders))
	mux.Handle("GET /orders/{id}", handleGetOrder(logger, orders))
}

func handleCreateOrder(logger *slog.Logger, orders OrderStore) http.Handler {
	type request struct {
		Customer string `json:"customer"`
		Cents    int    `json:"cents"`
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var in request
		if err := json.NewDecoder(r.Body).Decode(&in); err != nil || in.Customer == "" || in.Cents <= 0 {
			writeError(w, http.StatusBadRequest, "want a customer and a positive amount")
			return
		}
		o, err := orders.Create(r.Context(), in.Customer, in.Cents)
		if err != nil {
			logger.ErrorContext(r.Context(), "create order", "err", err)
			writeError(w, http.StatusInternalServerError, "internal error")
			return
		}
		writeJSON(w, http.StatusCreated, o)
	})
}

func handleGetOrder(logger *slog.Logger, orders OrderStore) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		id, err := strconv.ParseInt(r.PathValue("id"), 10, 64)
		if err != nil {
			writeError(w, http.StatusNotFound, "no such order")
			return
		}
		o, err := orders.Get(r.Context(), id)
		if errors.Is(err, ErrNotFound) {
			writeError(w, http.StatusNotFound, "no such order")
			return
		}
		if err != nil {
			logger.ErrorContext(r.Context(), "get order", "err", err)
			writeError(w, http.StatusInternalServerError, "internal error")
			return
		}
		writeJSON(w, http.StatusOK, o)
	})
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	json.NewEncoder(w).Encode(v)
}

func writeError(w http.ResponseWriter, status int, msg string) {
	writeJSON(w, status, map[string]string{"error": msg})
}

func logRequests(logger *slog.Logger, next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		next.ServeHTTP(w, r)
		logger.InfoContext(r.Context(), "request", "method", r.Method, "path", r.URL.Path,
			"duration", time.Since(start))
	})
}

// ---- package expiry ----

// Expirer is what the expiry loop needs from storage.
type Expirer interface {
	ExpirePending(ctx context.Context, createdBefore time.Time) (int64, error)
}

// RunExpiry expires unpaid orders every interval until ctx is cancelled.
func RunExpiry(ctx context.Context, logger *slog.Logger, orders Expirer, every, after time.Duration) error {
	t := time.NewTicker(every)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return nil
		case now := <-t.C:
			n, err := orders.ExpirePending(ctx, now.Add(-after))
			if err != nil {
				logger.ErrorContext(ctx, "expire orders", "err", err)
				continue
			}
			logger.InfoContext(ctx, "expired orders", "count", n)
		}
	}
}

// ---- cmd/orders ----

func main() {
	if err := run(context.Background(), os.Args[1:], os.Getenv, os.Stdout); err != nil {
		fmt.Fprintf(os.Stderr, "orders: %v\n", err)
		os.Exit(1)
	}
}

func run(ctx context.Context, args []string, getenv func(string) string, stdout io.Writer) error {
	logger := slog.New(slog.NewJSONHandler(stdout, nil))
	addr := getEnv(getenv, "ADDR", ":8080")
	expireAfter, err := time.ParseDuration(getEnv(getenv, "EXPIRE_AFTER", "30m"))
	if err != nil {
		return fmt.Errorf("EXPIRE_AFTER: %w", err)
	}
	db, err := sql.Open("pgx", getenv("DATABASE_URL"))
	if err != nil {
		return fmt.Errorf("open database: %w", err)
	}
	defer db.Close()
	orders := NewPostgres(db)

	go RunExpiry(ctx, logger, orders, time.Minute, expireAfter)
	logger.Info("listening", "addr", addr)
	return http.ListenAndServe(addr, NewServer(logger, orders))
}

func getEnv(getenv func(string) string, key, fallback string) string {
	if v := getenv(key); v != "" {
		return v
	}
	return fallback
}
