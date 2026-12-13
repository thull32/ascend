package main

import (
	"fmt"
	"strings"
)

type Event struct {
	Kind, Msg string
}

// A Formatter renders an event for one destination.
type Formatter interface {
	Format(Event) string
}

// Notifier sends events, rendered by the Formatter it was given.
type Notifier struct {
	format  Formatter
	deliver func(string)
}

func NewNotifier(f Formatter, deliver func(string)) *Notifier {
	return &Notifier{format: f, deliver: deliver}
}

// Send formats the event and delivers it.
func (n *Notifier) Send(e Event) {
	n.deliver(n.format.Format(e))
}

// PlainText renders "[kind] message".
type PlainText struct{}

func (PlainText) Format(e Event) string {
	return fmt.Sprintf("[%s] %s", e.Kind, e.Msg)
}

// Slack renders an event with Slack markup.
type Slack struct{}

func (Slack) Format(e Event) string {
	return fmt.Sprintf(":rotating_light: *%s* %s", strings.ToUpper(e.Kind), e.Msg)
}

// FormatterFunc lets an ordinary function be a Formatter.
type FormatterFunc func(Event) string

func (f FormatterFunc) Format(e Event) string { return f(e) }

func main() {
	stdout := func(text string) { fmt.Println(text) }
	e := Event{"deploy", "api v2.3.1 is live"}
	NewNotifier(PlainText{}, stdout).Send(e)
	NewNotifier(Slack{}, stdout).Send(e)
	NewNotifier(FormatterFunc(func(e Event) string { return e.Msg }), stdout).Send(e)
}
