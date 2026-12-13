// Command notify shows a justified buffer of one: a wake-up signal whose
// non-blocking sends coalesce, so a burst of changes costs one wake-up.
package main

import "fmt"

// Notifier wakes a waiting goroutine when something has changed. Any number
// of Notify calls between two wake-ups coalesce into one.
type Notifier struct {
	ch chan struct{} // capacity 1: "there is news", not "here are 1,000 news items"
}

func NewNotifier() *Notifier { return &Notifier{ch: make(chan struct{}, 1)} }

// Notify never blocks. If a wake-up is already pending, this one merges into it.
func (n *Notifier) Notify() {
	select {
	case n.ch <- struct{}{}:
	default:
	}
}

// C is the channel a worker waits on.
func (n *Notifier) C() <-chan struct{} { return n.ch }

func main() {
	n := NewNotifier()
	for range 1000 {
		n.Notify() // a burst of changes while the worker is busy
	}
	fmt.Println("wake-ups pending after 1000 notifications:", len(n.ch))
}
