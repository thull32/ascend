// Package webhook delivers events to a customer's HTTPS endpoint.
// This file is the config-struct version of its constructor.
package webhook

import (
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

// Config configures a Sender. The zero value of every field selects its default.
type Config struct {
	// Timeout bounds each delivery attempt. Zero means 5s.
	Timeout time.Duration
	// Retries is how many times a failed delivery is retried.
	// Zero means 3; a negative value means never retry.
	Retries int
	// Logger receives a line for each failed attempt. Nil means slog.Default().
	Logger *slog.Logger
}

// New returns a Sender for endpoint, which must be an https URL.
func New(endpoint string, cfg Config) (*Sender, error) {
	u, err := url.Parse(endpoint)
	if err != nil {
		return nil, fmt.Errorf("webhook: %w", err)
	}
	if u.Scheme != "https" {
		return nil, fmt.Errorf("webhook: endpoint %q is not https", endpoint)
	}
	if cfg.Timeout < 0 {
		return nil, fmt.Errorf("webhook: negative timeout %v", cfg.Timeout)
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
