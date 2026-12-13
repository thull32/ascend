package main

type Notifier struct{ deliver func(string) }

type SlackNotifier struct{ Notifier }

// audit records every notifier the service starts.
func audit(n *Notifier) {}

func main() {
	s := &SlackNotifier{}
	audit(s)
	var n Notifier = *s
	_ = n
}
