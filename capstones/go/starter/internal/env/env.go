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
	"log/slog"
	"time"
)

// A Reader reads variables through a lookup function and remembers what was
// wrong with them. Its methods return a usable value even after a problem,
// the default or zero, so that reading can go on; Err reports the problems.
type Reader struct {
	// TODO(milestone 5)
}

// New returns a Reader that looks variables up with getenv (os.Getenv, or a
// map's lookup in tests). An empty value counts as unset.
func New(getenv func(string) string) *Reader {
	panic("TODO(milestone 5)")
}

// Err returns every problem found so far, or nil.
func (r *Reader) Err() error {
	panic("TODO(milestone 5): errors.Join")
}

// String returns the variable, or def if it is unset.
func (r *Reader) String(name, def string) string {
	panic("TODO(milestone 5)")
}

// Required returns the variable, which must be set.
func (r *Reader) Required(name string) string {
	panic("TODO(milestone 5)")
}

// Int returns the variable as an integer from lo to hi, or def if it is unset.
func (r *Reader) Int(name string, def, lo, hi int) int {
	panic("TODO(milestone 5)")
}

// Millis returns the variable, a whole number of milliseconds from lo to hi,
// as a duration, or def milliseconds if it is unset.
func (r *Reader) Millis(name string, def, lo, hi int) time.Duration {
	panic("TODO(milestone 5)")
}

// Seconds returns the variable, a whole number of seconds from lo to hi, as a
// duration, or def seconds if it is unset.
func (r *Reader) Seconds(name string, def, lo, hi int) time.Duration {
	panic("TODO(milestone 5)")
}

// LogLevel returns the variable as a log level, one of debug, info, warn and
// error in any case, or info if it is unset.
func (r *Reader) LogLevel(name string) slog.Level {
	panic("TODO(milestone 5)")
}
