// Command after is before.go restructured: main only calls run; run loads the
// configuration, builds each dependency with its constructor, serves, waits
// for a signal and shuts down in reverse order; NewServer takes every
// dependency as an argument and returns the routed handler. The file stands
// alone so that it compiles; the "package" comments mark where each part
// lives in the repository:
//
//	cmd/orders/main.go       main, run, loadConfig, newAdmin
//	internal/order/order.go  Order, ErrNotFound: no HTTP, no SQL
//	internal/store/          Postgres, which satisfies both interfaces below
//	internal/httpapi/        NewServer, addRoutes, handlers, OrderStore
//	internal/expiry/         Run, Expirer
//
// The tests at the end live in cmd/orders/main_test.go and
// internal/httpapi/server_test.go.
package main

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"os/signal"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"testing"
	"time"

	_ "github.com/jackc/pgx/v5/stdlib"
	"golang.org/x/sync/errgroup"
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

type config struct {
	addr, adminAddr string
	databaseURL     string
	expireAfter     time.Duration
	drainDelay      time.Duration
	shutdownTimeout time.Duration
}

// loadConfig is the configuration lesson's Load, cut down to this service.
func loadConfig(args []string, getenv func(string) string) (config, error) {
	fs := flag.NewFlagSet("orders", flag.ContinueOnError)
	cfg := config{databaseURL: getenv("DATABASE_URL")}
	fs.StringVar(&cfg.addr, "addr", or(getenv("ADDR"), ":8080"), "public listen address")
	fs.StringVar(&cfg.adminAddr, "admin-addr", or(getenv("ADMIN_ADDR"), ":9090"), "health listen address")
	var errs []error
	for _, d := range []struct {
		dst      *time.Duration
		key, def string
	}{
		{&cfg.expireAfter, "EXPIRE_AFTER", "30m"},
		{&cfg.drainDelay, "DRAIN_DELAY", "5s"},
		{&cfg.shutdownTimeout, "SHUTDOWN_TIMEOUT", "20s"},
	} {
		v := or(getenv(d.key), d.def)
		var err error
		if *d.dst, err = time.ParseDuration(v); err != nil || *d.dst < 0 {
			errs = append(errs, fmt.Errorf("%s=%q: want a duration such as %s", d.key, v, d.def))
		}
	}
	if cfg.databaseURL == "" {
		errs = append(errs, errors.New("DATABASE_URL is required"))
	}
	errs = append(errs, fs.Parse(args))
	return cfg, errors.Join(errs...)
}

func or(v, fallback string) string {
	if v != "" {
		return v
	}
	return fallback
}

// newAdmin serves the readiness probe on the internal listener.
func newAdmin(ready *atomic.Bool, db *sql.DB) http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /livez", func(w http.ResponseWriter, r *http.Request) {})
	mux.HandleFunc("GET /readyz", func(w http.ResponseWriter, r *http.Request) {
		ctx, cancel := context.WithTimeout(r.Context(), time.Second)
		defer cancel()
		if !ready.Load() || db.PingContext(ctx) != nil {
			w.WriteHeader(http.StatusServiceUnavailable)
		}
	})
	return mux
}

func main() {
	if err := run(context.Background(), os.Args[1:], os.Getenv, os.Stdout); err != nil {
		fmt.Fprintf(os.Stderr, "orders: %v\n", err)
		os.Exit(1)
	}
}

// run is the whole program. Everything it uses from the operating system
// arrives as an argument, so a test can call it.
func run(ctx context.Context, args []string, getenv func(string) string, stdout io.Writer) error {
	ctx, stop := signal.NotifyContext(ctx, os.Interrupt, syscall.SIGTERM)
	defer stop()

	cfg, err := loadConfig(args, getenv)
	if err != nil {
		return err
	}
	logger := slog.New(slog.NewJSONHandler(stdout, nil))

	db, err := sql.Open("pgx", cfg.databaseURL)
	if err != nil {
		return fmt.Errorf("open database: %w", err)
	}
	defer db.Close() // last: everything that uses it has stopped by then
	orders := NewPostgres(db)

	ln, err := net.Listen("tcp", cfg.addr)
	if err != nil {
		return err
	}
	adminLn, err := net.Listen("tcp", cfg.adminAddr)
	if err != nil {
		ln.Close()
		return err
	}
	var ready atomic.Bool
	srv := &http.Server{Handler: NewServer(logger, orders), ReadHeaderTimeout: 5 * time.Second}
	admin := &http.Server{Handler: newAdmin(&ready, db), ReadHeaderTimeout: 5 * time.Second}

	ready.Store(true) // the listeners are bound; set before a failure can clear it
	g, ctx := errgroup.WithContext(ctx)
	g.Go(func() error { return serve(srv, ln) })
	g.Go(func() error { return serve(admin, adminLn) })
	g.Go(func() error { return RunExpiry(ctx, logger, orders, time.Minute, cfg.expireAfter) })
	g.Go(func() error {
		<-ctx.Done() // a signal, or one of the goroutines above failed
		ready.Store(false)
		logger.Info("shutting down", "drain_delay", cfg.drainDelay.String())
		time.Sleep(cfg.drainDelay) // let the load balancer see /readyz fail
		sctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), cfg.shutdownTimeout)
		defer cancel()
		return errors.Join(srv.Shutdown(sctx), admin.Shutdown(sctx))
	})
	logger.Info("serving", "addr", ln.Addr().String(), "admin_addr", adminLn.Addr().String())
	err = g.Wait()
	logger.Info("stopped", "err", err)
	return err
}

// serve runs srv on ln until Shutdown, which is not an error.
func serve(srv *http.Server, ln net.Listener) error {
	if err := srv.Serve(ln); !errors.Is(err, http.ErrServerClosed) {
		return err
	}
	return nil
}

// ---- internal/httpapi/server_test.go ----

// memoryOrders is the tests' OrderStore: a map behind a mutex.
type memoryOrders struct {
	mu     sync.Mutex
	orders map[int64]Order
}

func (m *memoryOrders) Create(_ context.Context, customer string, cents int) (Order, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	o := Order{ID: int64(len(m.orders) + 1), Customer: customer, Cents: cents, Status: "pending"}
	m.orders[o.ID] = o
	return o, nil
}

func (m *memoryOrders) Get(_ context.Context, id int64) (Order, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	o, ok := m.orders[id]
	if !ok {
		return Order{}, ErrNotFound
	}
	return o, nil
}

func TestCreateThenGet(t *testing.T) {
	srv := httptest.NewServer(NewServer(slog.New(slog.DiscardHandler), &memoryOrders{orders: map[int64]Order{}}))
	defer srv.Close()

	resp, err := http.Post(srv.URL+"/orders", "application/json", strings.NewReader(`{"customer":"ana","cents":4200}`))
	if err != nil {
		t.Fatal(err)
	}
	var created Order
	json.NewDecoder(resp.Body).Decode(&created)
	resp.Body.Close()
	if resp.StatusCode != http.StatusCreated || created.ID == 0 {
		t.Fatalf("POST /orders = %d %+v; want 201 and an ID", resp.StatusCode, created)
	}

	resp, err = http.Get(fmt.Sprintf("%s/orders/%d", srv.URL, created.ID))
	if err != nil {
		t.Fatal(err)
	}
	var got Order
	json.NewDecoder(resp.Body).Decode(&got)
	resp.Body.Close()
	if resp.StatusCode != http.StatusOK || got.Customer != "ana" {
		t.Errorf("GET /orders/%d = %d %+v; want 200 and customer ana", created.ID, resp.StatusCode, got)
	}
}

// ---- cmd/orders/main_test.go ----

func TestRunRejectsBadConfigurationBeforeStarting(t *testing.T) {
	err := run(context.Background(), nil, func(string) string { return "" }, io.Discard)
	if err == nil || !strings.Contains(err.Error(), "DATABASE_URL") {
		t.Fatalf("run with an empty environment = %v; want an error naming DATABASE_URL", err)
	}
}

func TestRunStopsWhenItsContextIsCancelled(t *testing.T) {
	env := map[string]string{
		"DATABASE_URL": "postgres://orders@127.0.0.1:1/orders", // never dialled in this test
		"ADDR":         "127.0.0.1:0",
		"ADMIN_ADDR":   "127.0.0.1:0",
		"DRAIN_DELAY":  "0s",
	}
	ctx, cancel := context.WithCancel(context.Background())
	var out bytes.Buffer
	done := make(chan error, 1)
	go func() { done <- run(ctx, nil, func(k string) string { return env[k] }, &out) }()

	cancel()
	select {
	case err := <-done:
		if err != nil {
			t.Fatalf("run after cancel = %v; want nil", err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("run did not return within 5s of its context being cancelled")
	}
	t.Logf("run's log:\n%s", out.String())
}
