// Package webhook delivers events to a customer's HTTPS endpoint.
// This file is the builder version of its constructor.
package webhook

import (
	"errors"
	"fmt"
	"log/slog"
	"net/url"
	"time"
)

// Sender delivers events to one endpoint.
type Sender struct {
	endpoint *url.URL
	timeout  time.Duration
	retries  int
	logger   *slog.Logger
}

// Builder collects a Sender's settings; Build validates them.
type Builder struct {
	endpoint string
	s        Sender
	err      error // the first invalid setting, reported by Build
}

func NewBuilder(endpoint string) *Builder {
	return &Builder{endpoint: endpoint, s: Sender{timeout: 5 * time.Second, retries: 3, logger: slog.Default()}}
}

func (b *Builder) Timeout(d time.Duration) *Builder {
	if d <= 0 && b.err == nil {
		b.err = fmt.Errorf("webhook: timeout %v is not positive", d)
	}
	b.s.timeout = d
	return b
}

func (b *Builder) Retries(n int) *Builder {
	if n < 0 && b.err == nil {
		b.err = fmt.Errorf("webhook: negative retries %d", n)
	}
	b.s.retries = n
	return b
}

func (b *Builder) Logger(l *slog.Logger) *Builder {
	if l == nil && b.err == nil {
		b.err = errors.New("webhook: nil logger")
	}
	b.s.logger = l
	return b
}

func (b *Builder) Build() (*Sender, error) {
	if b.err != nil {
		return nil, b.err
	}
	u, err := url.Parse(b.endpoint)
	if err != nil {
		return nil, fmt.Errorf("webhook: %w", err)
	}
	if u.Scheme != "https" {
		return nil, fmt.Errorf("webhook: endpoint %q is not https", b.endpoint)
	}
	s := b.s
	s.endpoint = u
	return &s, nil
}
