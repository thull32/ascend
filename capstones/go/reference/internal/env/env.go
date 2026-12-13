// Package env reads configuration from environment variables.
//
// A Reader collects every problem instead of stopping at the first, so that a
// misconfigured process reports all of its mistakes at once, each naming its
// variable:
//
//	e := env.New(os.Getenv)
//	addr := e.String("JOBQ_ADDR", "127.0.0.1:8080")
//	workers := e.Int("JOBQ_CONCURRENCY", 4, 1, 100)
//	if err := e.Err(); err != nil {
//		return err
//	}
package env

import (
	"errors"
	"fmt"
	"log/slog"
	"strconv"
	"strings"
	"time"
)

// A Reader reads variables through a lookup function and remembers what was
// wrong with them. Its methods return a usable value even after a problem,
// the default or zero, so that reading can go on; Err reports the problems.
type Reader struct {
	getenv func(string) string
	errs   []error
}

// New returns a Reader that looks variables up with getenv (os.Getenv, or a
// map's lookup in tests). An empty value counts as unset.
func New(getenv func(string) string) *Reader {
	return &Reader{getenv: getenv}
}

// Err returns every problem found so far, or nil.
func (r *Reader) Err() error {
	return errors.Join(r.errs...)
}

func (r *Reader) fail(name, format string, args ...any) {
	r.errs = append(r.errs, fmt.Errorf("%s: %s", name, fmt.Sprintf(format, args...)))
}

// String returns the variable, or def if it is unset.
func (r *Reader) String(name, def string) string {
	if v := r.getenv(name); v != "" {
		return v
	}
	return def
}

// Required returns the variable, which must be set.
func (r *Reader) Required(name string) string {
	v := r.getenv(name)
	if v == "" {
		r.fail(name, "is required")
	}
	return v
}

// Int returns the variable as an integer from lo to hi, or def if it is unset.
func (r *Reader) Int(name string, def, lo, hi int) int {
	v := r.getenv(name)
	if v == "" {
		return def
	}
	n, err := strconv.Atoi(v)
	if err != nil || n < lo || n > hi {
		r.fail(name, "must be an integer from %d to %d, not %q", lo, hi, v)
		return def
	}
	return n
}

// Millis returns the variable, a whole number of milliseconds from lo to hi,
// as a duration, or def milliseconds if it is unset.
func (r *Reader) Millis(name string, def, lo, hi int) time.Duration {
	return time.Duration(r.Int(name, def, lo, hi)) * time.Millisecond
}

// LogLevel returns the variable as a log level, one of debug, info, warn and
// error in any case, or info if it is unset.
func (r *Reader) LogLevel(name string) slog.Level {
	switch v := strings.ToLower(r.getenv(name)); v {
	case "debug":
		return slog.LevelDebug
	case "", "info":
		return slog.LevelInfo
	case "warn":
		return slog.LevelWarn
	case "error":
		return slog.LevelError
	default:
		r.fail(name, "must be debug, info, warn or error, not %q", v)
		return slog.LevelInfo
	}
}

// Seconds returns the variable, a whole number of seconds from lo to hi, as a
// duration, or def seconds if it is unset.
func (r *Reader) Seconds(name string, def, lo, hi int) time.Duration {
	return time.Duration(r.Int(name, def, lo, hi)) * time.Second
}
