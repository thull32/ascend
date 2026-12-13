package exercise

import (
	"errors"
	"fmt"
	"log/slog"
	"net/url"
	"strconv"
	"time"
)

// Secret holds a credential. It redacts itself on every path that prints:
// fmt's %v and %s (String), %#v (GoString), slog (LogValue) and
// encoding/json, which slog's JSON handler uses for nested values.
type Secret string

func (Secret) String() string               { return "[REDACTED]" }
func (Secret) GoString() string             { return "[REDACTED]" }
func (Secret) LogValue() slog.Value         { return slog.StringValue("[REDACTED]") }
func (Secret) MarshalJSON() ([]byte, error) { return []byte(`"[REDACTED]"`), nil }

// Config is the orders service's configuration.
type Config struct {
	Addr        string
	DatabaseURL Secret
	Workers     int
	Timeout     time.Duration
}

// Load reads the configuration through getenv: os.Getenv in main, a map in
// tests. ADDR, WORKERS and REQUEST_TIMEOUT have defaults; DATABASE_URL does not.
// It reports every problem at once, each naming its variable.
func Load(getenv func(string) string) (Config, error) {
	cfg := Config{Addr: ":8080", Workers: 4, Timeout: 5 * time.Second}
	var errs []error

	if v := getenv("ADDR"); v != "" {
		cfg.Addr = v
	}

	cfg.DatabaseURL = Secret(getenv("DATABASE_URL"))
	if cfg.DatabaseURL == "" {
		errs = append(errs, errors.New("DATABASE_URL is required"))
	} else if u, err := url.Parse(string(cfg.DatabaseURL)); err != nil || u.Scheme != "postgres" {
		// Not wrapped: url.Parse's message repeats the URL, password included.
		errs = append(errs, errors.New("DATABASE_URL: want postgres://user:password@host:port/db"))
	}

	if v := getenv("WORKERS"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n < 1 {
			errs = append(errs, fmt.Errorf("WORKERS=%q: want a whole number of at least 1", v))
		} else {
			cfg.Workers = n
		}
	}

	if v := getenv("REQUEST_TIMEOUT"); v != "" {
		d, err := time.ParseDuration(v)
		if err != nil || d <= 0 {
			errs = append(errs, fmt.Errorf("REQUEST_TIMEOUT=%q: want a positive duration such as 2s", v))
		} else {
			cfg.Timeout = d
		}
	}

	return cfg, errors.Join(errs...)
}
