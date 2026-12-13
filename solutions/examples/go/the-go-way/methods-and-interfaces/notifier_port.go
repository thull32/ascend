// Command notifier_port is the first-month port of the lesson's Python
// notifier: an interface shaped like the abstract base class, declared by
// the package that implements it.
package main

import (
	"errors"
	"fmt"
)

// Notifier is everything a notifier can do, like the Python ABC.
type Notifier interface {
	Send(to, msg string) error
	SendBulk(to []string, msg string) error
	Sent() int
	Close() error
}

type EmailNotifier struct {
	host string
	sent int
}

func NewEmailNotifier(host string) Notifier {
	return EmailNotifier{host: host}
}

func (n EmailNotifier) Send(to, msg string) error {
	if to == "" {
		return errors.New("no recipient")
	}
	n.sent++ // deliver through n.host, then count it
	return nil
}

func (n EmailNotifier) SendBulk(to []string, msg string) error {
	for _, addr := range to {
		if err := n.Send(addr, msg); err != nil {
			return err
		}
	}
	return nil
}

func (n EmailNotifier) Sent() int    { return n.sent }
func (n EmailNotifier) Close() error { return nil }

// Welcome is the consumer. It sends one message, but asks for a Notifier.
func Welcome(n Notifier, email string) error {
	return n.Send(email, "Welcome aboard")
}

// mockNotifier is what Welcome's test needs: all four methods, to test one.
type mockNotifier struct{ to []string }

func (m *mockNotifier) Send(to, msg string) error {
	m.to = append(m.to, to)
	return nil
}
func (m *mockNotifier) SendBulk(to []string, msg string) error { return nil }
func (m *mockNotifier) Sent() int                              { return len(m.to) }
func (m *mockNotifier) Close() error                           { return nil }

func main() {
	n := NewEmailNotifier("smtp.example.com")
	_ = Welcome(n, "ana@example.com")
	_ = Welcome(n, "bo@example.com")
	fmt.Println("sent:", n.Sent())

	m := &mockNotifier{}
	_ = Welcome(m, "cy@example.com")
	fmt.Println("mock saw:", m.to)
}
