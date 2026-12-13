// Command timeouts compares three ways to put a time limit on a select loop:
// time.After inside the loop, one timer for the whole loop, and one timer
// reset after every message.
package main

import (
	"errors"
	"fmt"
	"time"
)

// Reply is what awaitReply waits for.
type Reply struct{ Body string }

var errTimeout = errors.New("no reply in time")

// awaitReply waits once, for at most two seconds: time.After is the right tool.
func awaitReply(replies <-chan Reply) (Reply, error) {
	select {
	case r := <-replies:
		return r, nil
	case <-time.After(2 * time.Second):
		return Reply{}, errTimeout
	}
}

// collectAfter means to stop after limit, but time.After runs again on every
// iteration, so each message starts a new limit: it stops after limit of silence.
func collectAfter(msgs <-chan string, limit time.Duration) []string {
	var got []string
	for {
		select {
		case m := <-msgs:
			got = append(got, m)
		case <-time.After(limit):
			return got
		}
	}
}

// collectFor stops limit after it starts, however busy the stream is: the
// timer is created once, outside the loop.
func collectFor(msgs <-chan string, limit time.Duration) []string {
	var got []string
	t := time.NewTimer(limit)
	defer t.Stop()
	for {
		select {
		case m := <-msgs:
			got = append(got, m)
		case <-t.C:
			return got
		}
	}
}

// collectUntilQuiet stops after idle of silence, reusing one timer. Since
// Go 1.23, Reset needs no Stop-and-drain first: no stale tick can arrive.
func collectUntilQuiet(msgs <-chan string, idle time.Duration) []string {
	var got []string
	t := time.NewTimer(idle)
	defer t.Stop()
	for {
		select {
		case m := <-msgs:
			got = append(got, m)
			t.Reset(idle)
		case <-t.C:
			return got
		}
	}
}

// heartbeat sends a message every period, forever.
func heartbeat(period time.Duration) <-chan string {
	ch := make(chan string)
	go func() {
		for {
			time.Sleep(period)
			ch <- "ping"
		}
	}()
	return ch
}

func main() {
	_ = awaitReply
	for _, c := range []struct {
		name    string
		collect func(<-chan string, time.Duration) []string
	}{{"collectAfter", collectAfter}, {"collectFor", collectFor}, {"collectUntilQuiet", collectUntilQuiet}} {
		msgs := heartbeat(9 * time.Millisecond) // a message every 9ms
		done := make(chan int)
		start := time.Now()
		go func() { done <- len(c.collect(msgs, 50*time.Millisecond)) }()
		select {
		case n := <-done:
			fmt.Printf("%s: returned after %v with %d messages\n", c.name, time.Since(start).Round(10*time.Millisecond), n)
		case <-time.After(time.Second):
			fmt.Printf("%s: still collecting after 1s\n", c.name)
		}
	}
}
