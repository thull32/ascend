// Command notifier_idiom is the lesson's notifier as a Go engineer writes
// it. In real code EmailNotifier lives in package notify and Welcome, with
// the interface it needs, in package signup.
package main

import (
	"errors"
	"fmt"
)

// An EmailNotifier sends messages through an SMTP relay.
type EmailNotifier struct {
	host string
	sent int
}

// NewEmailNotifier returns a notifier that sends through host.
func NewEmailNotifier(host string) *EmailNotifier {
	return &EmailNotifier{host: host}
}

// Send delivers msg to one recipient.
func (n *EmailNotifier) Send(to, msg string) error {
	if to == "" {
		return errors.New("no recipient")
	}
	n.sent++ // deliver through n.host, then count it
	return nil
}

// Sent reports how many messages n has delivered.
func (n *EmailNotifier) Sent() int { return n.sent }

// --- package signup ---

// A sender delivers one message to one recipient.
type sender interface {
	Send(to, msg string) error
}

// Welcome sends a new user their welcome message.
func Welcome(s sender, email string) error {
	return s.Send(email, "Welcome aboard")
}

// --- signup's test ---

type fakeSender struct{ to []string }

func (f *fakeSender) Send(to, msg string) error {
	f.to = append(f.to, to)
	return nil
}

func main() {
	n := NewEmailNotifier("smtp.example.com")
	_ = Welcome(n, "ana@example.com")
	_ = Welcome(n, "bo@example.com")
	fmt.Println("sent:", n.Sent())

	f := &fakeSender{}
	_ = Welcome(f, "cy@example.com")
	fmt.Println("fake saw:", f.to)
}
