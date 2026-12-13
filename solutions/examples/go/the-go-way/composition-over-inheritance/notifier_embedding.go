package main

import (
	"fmt"
	"strings"
)

type Event struct {
	Kind, Msg string
}

// Notifier formats an event and hands the text to deliver.
type Notifier struct {
	deliver func(string)
}

// Format renders an event as plain text.
func (n *Notifier) Format(e Event) string {
	return fmt.Sprintf("[%s] %s", e.Kind, e.Msg)
}

// Send formats the event and delivers it.
func (n *Notifier) Send(e Event) {
	n.deliver(n.Format(e))
}

// SlackNotifier "overrides" Format, the way a subclass would.
type SlackNotifier struct {
	Notifier
}

// Format renders an event with Slack markup.
func (s *SlackNotifier) Format(e Event) string {
	return fmt.Sprintf(":rotating_light: *%s* %s", strings.ToUpper(e.Kind), e.Msg)
}

func main() {
	s := &SlackNotifier{Notifier{deliver: func(text string) { fmt.Println(text) }}}
	e := Event{"deploy", "api v2.3.1 is live"}
	fmt.Println(s.Format(e)) // the outer Format
	s.Send(e)                // Send calls the inner Format
}
