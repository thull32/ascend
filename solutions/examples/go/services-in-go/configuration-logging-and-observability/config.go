// Command config loads a service's configuration once, from flags and the
// environment, and refuses to start with a message naming every bad setting.
package main

import (
	"errors"
	"flag"
	"fmt"
	"log/slog"
	"net/url"
	"os"
	"time"
)

// Secret is a string that does not print itself, whichever way it is printed.
type Secret string

func (Secret) String() string               { return "[REDACTED]" } // fmt %v, %s
func (Secret) GoString() string             { return "[REDACTED]" } // fmt %#v
func (Secret) LogValue() slog.Value         { return slog.StringValue("[REDACTED]") }
func (Secret) MarshalJSON() ([]byte, error) { return []byte(`"[REDACTED]"`), nil }

// Reveal returns the secret itself, for the one call that needs it.
func (s Secret) Reveal() string { return string(s) }

// Config is everything that varies between deploys, parsed and checked once.
type Config struct {
	Addr            string        // -addr, ADDR
	AdminAddr       string        // -admin-addr, ADMIN_ADDR
	DatabaseURL     Secret        // DATABASE_URL (required; holds a password)
	LogLevel        slog.Level    // -log-level, LOG_LEVEL
	ShutdownTimeout time.Duration // SHUTDOWN_TIMEOUT
	OTLPEndpoint    string        // OTEL_EXPORTER_OTLP_ENDPOINT (optional)
}

// Load builds the configuration from defaults, then the environment, then
// command-line flags, and reports every problem at once, each naming its source.
func Load(args []string, getenv func(string) string) (Config, error) {
	cfg := Config{
		Addr:            ":8080",
		AdminAddr:       ":9090",
		LogLevel:        slog.LevelInfo,
		ShutdownTimeout: 20 * time.Second,
	}
	var errs []error

	if v := getenv("ADDR"); v != "" {
		cfg.Addr = v
	}
	if v := getenv("ADMIN_ADDR"); v != "" {
		cfg.AdminAddr = v
	}
	if v := getenv("LOG_LEVEL"); v != "" {
		if err := cfg.LogLevel.UnmarshalText([]byte(v)); err != nil {
			errs = append(errs, fmt.Errorf("LOG_LEVEL=%q: want debug, info, warn or error", v))
		}
	}
	if v := getenv("SHUTDOWN_TIMEOUT"); v != "" {
		d, err := time.ParseDuration(v)
		if err != nil || d <= 0 {
			errs = append(errs, fmt.Errorf("SHUTDOWN_TIMEOUT=%q: want a positive duration such as 20s", v))
		} else {
			cfg.ShutdownTimeout = d
		}
	}
	cfg.OTLPEndpoint = getenv("OTEL_EXPORTER_OTLP_ENDPOINT")

	cfg.DatabaseURL = Secret(getenv("DATABASE_URL"))
	if cfg.DatabaseURL == "" {
		errs = append(errs, errors.New("DATABASE_URL is required"))
	} else if u, err := url.Parse(cfg.DatabaseURL.Reveal()); err != nil || u.Scheme != "postgres" {
		// Never wrap err here: url.Parse's message repeats the URL.
		errs = append(errs, errors.New("DATABASE_URL: want postgres://user:password@host/db"))
	}

	// Flags win over the environment: each flag's default is the value so far.
	fs := flag.NewFlagSet("orders", flag.ContinueOnError)
	fs.StringVar(&cfg.Addr, "addr", cfg.Addr, "public listen address (env ADDR)")
	fs.StringVar(&cfg.AdminAddr, "admin-addr", cfg.AdminAddr, "metrics and health listen address (env ADMIN_ADDR)")
	fs.TextVar(&cfg.LogLevel, "log-level", cfg.LogLevel, "debug, info, warn or error (env LOG_LEVEL)")
	if err := fs.Parse(args); err != nil {
		errs = append(errs, err)
	}

	return cfg, errors.Join(errs...)
}

// LogValue lists the settings worth logging at start-up, by name.
func (c Config) LogValue() slog.Value {
	return slog.GroupValue(
		slog.String("addr", c.Addr),
		slog.String("admin_addr", c.AdminAddr),
		slog.String("log_level", c.LogLevel.String()),
		slog.String("shutdown_timeout", c.ShutdownTimeout.String()),
		slog.Bool("tracing", c.OTLPEndpoint != ""),
	)
}

func main() {
	cfg, err := Load(os.Args[1:], os.Getenv)
	if err != nil {
		fmt.Fprintf(os.Stderr, "orders: invalid configuration:\n%v\n", err)
		os.Exit(2)
	}
	logger := slog.New(slog.NewJSONHandler(os.Stdout, &slog.HandlerOptions{Level: cfg.LogLevel}))
	logger.Info("starting", "config", cfg)
}
