// Command notify shows why a lock is not held while calling code you do not
// control: Go's sync.Mutex is not reentrant, so a subscriber that calls back
// into the broker deadlocks a Publish that still holds the lock.
package main

import (
	"fmt"
	"slices"
	"sync"
)

type Event struct{ Name string }

type Broker struct {
	mu   sync.Mutex
	subs []func(Event) // guarded by mu
}

func (b *Broker) Subscribe(f func(Event)) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.subs = append(b.subs, f)
}

// Publish calls every subscriber. It copies the list under the lock and
// calls the subscribers after releasing it: a subscriber may be slow, and
// may call back into the Broker.
func (b *Broker) Publish(e Event) {
	b.mu.Lock()
	subs := slices.Clone(b.subs)
	b.mu.Unlock()
	for _, f := range subs {
		f(e)
	}
}

// PublishHoldingLock is the habit: the deferred Unlock runs after every
// subscriber has returned.
func (b *Broker) PublishHoldingLock(e Event) {
	b.mu.Lock()
	defer b.mu.Unlock()
	for _, f := range b.subs {
		f(e)
	}
}

func main() {
	b := &Broker{}
	b.Subscribe(func(e Event) {
		if e.Name == "first-login" {
			b.Subscribe(func(e Event) { fmt.Println("welcome-email saw", e.Name) })
		}
	})
	b.Publish(Event{"first-login"})
	b.Publish(Event{"logout"})
	b.PublishHoldingLock(Event{"first-login"})
	fmt.Println("never printed")
}
