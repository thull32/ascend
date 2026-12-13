// Jobq serves the jobq HTTP API, a durable job queue on Postgres. SPEC.md
// describes the API and the environment variables that configure it.
package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"os"
	"os/signal"
	"strconv"
	"syscall"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"example.com/jobq/internal/api"
	"example.com/jobq/internal/env"
	"example.com/jobq/internal/pgstore"
	"example.com/jobq/migrations"
)

func main() {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	if err := run(ctx, os.Getenv, os.Stdout); err != nil {
		fmt.Fprintf(os.Stderr, "jobq: %v\n", err)
		os.Exit(1)
	}
}

type config struct {
	db              *pgxpool.Config
	addr            string
	logLevel        slog.Level
	backoffBase     time.Duration
	shutdownTimeout time.Duration
	dbTimeout       time.Duration
}

func loadConfig(getenv func(string) string) (config, error) {
	e := env.New(getenv)
	c := config{
		addr:            e.String("JOBQ_ADDR", "127.0.0.1:8080"),
		logLevel:        e.LogLevel("JOBQ_LOG_LEVEL"),
		backoffBase:     e.Millis("JOBQ_BACKOFF_SCALE_MS", 1000, 1, 60_000),
		shutdownTimeout: e.Millis("JOBQ_SHUTDOWN_TIMEOUT_MS", 10_000, 0, 3_600_000),
		dbTimeout:       e.Millis("JOBQ_DB_TIMEOUT_MS", 5000, 1, 60_000),
	}
	var errs []error
	if url := e.Required("DATABASE_URL"); url != "" {
		db, err := pgxpool.ParseConfig(url) // its errors hide the password
		if err != nil {
			errs = append(errs, fmt.Errorf("DATABASE_URL: %w", err))
		}
		c.db = db
	}
	if host, port, err := net.SplitHostPort(c.addr); err != nil {
		errs = append(errs, fmt.Errorf("JOBQ_ADDR: %w", err))
	} else if _, err := strconv.ParseUint(port, 10, 16); err != nil {
		errs = append(errs, fmt.Errorf("JOBQ_ADDR: port %q of host %q is not a port number", port, host))
	}
	if err := errors.Join(append([]error{e.Err()}, errs...)...); err != nil {
		return config{}, err
	}
	c.db.ConnConfig.ConnectTimeout = c.dbTimeout
	return c, nil
}

// migrateTimeout bounds applying migrations, which may take longer than one
// ordinary query.
const migrateTimeout = time.Minute

// poolCloseTimeout bounds closing the database pool at exit. Closing idle
// connections takes milliseconds, but pgx spends up to 15 s trying to cancel
// the query of a connection abandoned mid-request, and a hung database must
// not hold the process past its shutdown timeout.
const poolCloseTimeout = time.Second

// run serves until ctx is cancelled, then shuts down gracefully. It returns an
// error only if the server could not start or stopped by itself.
func run(ctx context.Context, getenv func(string) string, stdout io.Writer) error {
	cfg, err := loadConfig(getenv)
	if err != nil {
		return fmt.Errorf("invalid configuration:\n%w", err)
	}
	logger := slog.New(slog.NewJSONHandler(stdout, &slog.HandlerOptions{Level: cfg.logLevel}))

	pool, err := pgxpool.NewWithConfig(ctx, cfg.db)
	if err != nil {
		return fmt.Errorf("creating the database pool: %w", err)
	}
	err = serve(ctx, cfg, pool, logger)

	closed := make(chan struct{})
	go func() {
		pool.Close()
		close(closed)
	}()
	select {
	case <-closed:
	case <-time.After(poolCloseTimeout):
		// The goroutine is abandoned to the process's exit.
		logger.Warn("closing the database pool timed out")
	}
	return err
}

// serve migrates the database, then serves the API until ctx is cancelled.
func serve(ctx context.Context, cfg config, pool *pgxpool.Pool, logger *slog.Logger) error {
	migrateCtx, cancel := context.WithTimeout(ctx, migrateTimeout)
	err := migrations.Apply(migrateCtx, pool)
	cancel()
	if err != nil {
		return fmt.Errorf("migrating the database: %w", err)
	}

	handler := api.New(pgstore.New(pool, pgstore.Config{BackoffBase: cfg.backoffBase, Timeout: cfg.dbTimeout}), logger)
	// The handlers' contexts derive from base, which is cancelled if the
	// shutdown times out, so that requests still running give up their
	// database connections.
	base, abandon := context.WithCancel(context.WithoutCancel(ctx))
	defer abandon()
	srv := &http.Server{
		Handler:           handler,
		ReadHeaderTimeout: 5 * time.Second,
		ReadTimeout:       30 * time.Second,
		WriteTimeout:      30 * time.Second,
		IdleTimeout:       2 * time.Minute,
		ErrorLog:          slog.NewLogLogger(logger.Handler(), slog.LevelWarn),
		BaseContext:       func(net.Listener) context.Context { return base },
	}
	ln, err := net.Listen("tcp", cfg.addr)
	if err != nil {
		return err
	}
	served := make(chan error, 1)
	go func() { served <- srv.Serve(ln) }()
	logger.Info("listening", "addr", ln.Addr().String())

	select {
	case err := <-served:
		return fmt.Errorf("serving: %w", err)
	case <-ctx.Done():
	}

	logger.Info("shutting down", "cause", context.Cause(ctx).Error(), "timeout", cfg.shutdownTimeout.String())
	handler.BeginShutdown()
	shutdownCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), cfg.shutdownTimeout)
	defer cancel()
	if err := srv.Shutdown(shutdownCtx); err != nil {
		logger.Warn("shutdown timed out: abandoning the requests still running", "error", err)
		abandon()
		srv.Close() // its only error would be the listener's, closed already
	}
	<-served // Serve has returned http.ErrServerClosed
	logger.Info("stopped")
	return nil
}
