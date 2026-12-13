// aux: measures allocations and time per constructor call for the config struct, functional options and builder; the lesson shows its numbers
// Command options_cost builds the lesson's webhook Sender 3 ways, each setting the same
// three values, and reports allocations and nanoseconds per call (testing.Benchmark).
package main

import (
	"errors"
	"fmt"
	"log/slog"
	"net/url"
	"testing"
	"time"
)

type Sender struct {
	endpoint *url.URL
	timeout  time.Duration
	retries  int
	logger   *slog.Logger
}

func parse(endpoint string) (*url.URL, error) {
	u, err := url.Parse(endpoint)
	if err != nil {
		return nil, err
	}
	if u.Scheme != "https" {
		return nil, errors.New("not https")
	}
	return u, nil
}

// Config struct.

type Config struct {
	Timeout time.Duration
	Retries int
	Logger  *slog.Logger
}

func NewWithConfig(endpoint string, cfg Config) (*Sender, error) {
	u, err := parse(endpoint)
	if err != nil {
		return nil, err
	}
	s := &Sender{endpoint: u, timeout: 5 * time.Second, retries: 3, logger: slog.Default()}
	if cfg.Timeout > 0 {
		s.timeout = cfg.Timeout
	}
	switch {
	case cfg.Retries < 0:
		s.retries = 0
	case cfg.Retries > 0:
		s.retries = cfg.Retries
	}
	if cfg.Logger != nil {
		s.logger = cfg.Logger
	}
	return s, nil
}

// Functional options.

type Option func(*Sender) error

func WithTimeout(d time.Duration) Option {
	return func(s *Sender) error {
		if d <= 0 {
			return errors.New("bad timeout")
		}
		s.timeout = d
		return nil
	}
}

func WithRetries(n int) Option {
	return func(s *Sender) error {
		if n < 0 {
			return errors.New("bad retries")
		}
		s.retries = n
		return nil
	}
}

func WithLogger(l *slog.Logger) Option {
	return func(s *Sender) error {
		if l == nil {
			return errors.New("nil logger")
		}
		s.logger = l
		return nil
	}
}

func NewWithOptions(endpoint string, opts ...Option) (*Sender, error) {
	u, err := parse(endpoint)
	if err != nil {
		return nil, err
	}
	s := &Sender{endpoint: u, timeout: 5 * time.Second, retries: 3, logger: slog.Default()}
	for _, opt := range opts {
		if err := opt(s); err != nil {
			return nil, err
		}
	}
	return s, nil
}

// Builder.

type Builder struct {
	endpoint string
	s        Sender
	err      error
}

func NewBuilder(endpoint string) *Builder {
	return &Builder{endpoint: endpoint, s: Sender{timeout: 5 * time.Second, retries: 3, logger: slog.Default()}}
}

func (b *Builder) Timeout(d time.Duration) *Builder {
	if d <= 0 && b.err == nil {
		b.err = errors.New("bad timeout")
	}
	b.s.timeout = d
	return b
}

func (b *Builder) Retries(n int) *Builder {
	if n < 0 && b.err == nil {
		b.err = errors.New("bad retries")
	}
	b.s.retries = n
	return b
}

func (b *Builder) Logger(l *slog.Logger) *Builder {
	if l == nil && b.err == nil {
		b.err = errors.New("nil logger")
	}
	b.s.logger = l
	return b
}

func (b *Builder) Build() (*Sender, error) {
	if b.err != nil {
		return nil, b.err
	}
	u, err := parse(b.endpoint)
	if err != nil {
		return nil, err
	}
	s := b.s
	s.endpoint = u
	return &s, nil
}

var sink *Sender

func main() {
	const endpoint = "https://hooks.example.com/orders"
	logger := slog.Default()
	timeout, retries := 2*time.Second, 0
	cases := []struct {
		name string
		f    func()
	}{
		{"url.Parse alone", func() { u, _ := url.Parse(endpoint); sink = &Sender{endpoint: u} }},
		{"config struct", func() {
			sink, _ = NewWithConfig(endpoint, Config{Timeout: timeout, Retries: -1, Logger: logger})
		}},
		{"functional options", func() {
			sink, _ = NewWithOptions(endpoint, WithTimeout(timeout), WithRetries(retries), WithLogger(logger))
		}},
		{"builder", func() {
			sink, _ = NewBuilder(endpoint).Timeout(timeout).Retries(retries).Logger(logger).Build()
		}},
	}
	for _, c := range cases {
		r := testing.Benchmark(func(b *testing.B) {
			b.ReportAllocs()
			for b.Loop() {
				c.f()
			}
		})
		fmt.Printf("%-20s %3d allocs/op %5d B/op %6.0f ns/op\n", c.name, r.AllocsPerOp(), r.AllocedBytesPerOp(), float64(r.T.Nanoseconds())/float64(r.N))
	}
}
