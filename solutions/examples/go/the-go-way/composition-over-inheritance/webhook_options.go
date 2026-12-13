// Package webhook delivers events to a customer's HTTPS endpoint.
// This file is the functional-options version of its constructor.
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

// An Option configures a Sender.
type Option func(*Sender) error

// WithTimeout bounds each delivery attempt. Default: 5s.
func WithTimeout(d time.Duration) Option {
	return func(s *Sender) error {
		if d <= 0 {
			return fmt.Errorf("webhook: timeout %v is not positive", d)
		}
		s.timeout = d
		return nil
	}
}

// WithRetries sets how many times a failed delivery is retried; 0 disables
// retrying. Default: 3.
func WithRetries(n int) Option {
	return func(s *Sender) error {
		if n < 0 {
			return fmt.Errorf("webhook: negative retries %d", n)
		}
		s.retries = n
		return nil
	}
}

// WithLogger sets where failed attempts are logged. Default: slog.Default().
func WithLogger(l *slog.Logger) Option {
	return func(s *Sender) error {
		if l == nil {
			return errors.New("webhook: nil logger")
		}
		s.logger = l
		return nil
	}
}

// New returns a Sender for endpoint, which must be an https URL.
func New(endpoint string, opts ...Option) (*Sender, error) {
	u, err := url.Parse(endpoint)
	if err != nil {
		return nil, fmt.Errorf("webhook: %w", err)
	}
	if u.Scheme != "https" {
		return nil, fmt.Errorf("webhook: endpoint %q is not https", endpoint)
	}
	s := &Sender{endpoint: u, timeout: 5 * time.Second, retries: 3, logger: slog.Default()}
	for _, opt := range opts {
		if err := opt(s); err != nil {
			return nil, err
		}
	}
	return s, nil
}
