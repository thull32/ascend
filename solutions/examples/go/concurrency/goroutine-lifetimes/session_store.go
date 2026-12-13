// Command session_store measures the opening example of the lesson: a
// session store whose janitor goroutine never stops (NewSessionStore), and
// the same store with an owner's API (Run, and ManagedStore with Close).
package main

import (
	"context"
	"fmt"
	"runtime"
	"strconv"
	"sync"
	"time"
)

type session struct {
	user    string
	expires time.Time
}

type SessionStore struct {
	mu       sync.Mutex
	sessions map[string]session
	ttl      time.Duration
}

func NewSessionStore(ttl time.Duration) *SessionStore {
	s := &SessionStore{sessions: make(map[string]session), ttl: ttl}
	go s.janitor() // a daemon thread, Go edition
	return s
}

func (s *SessionStore) janitor() {
	for now := range time.Tick(time.Minute) {
		s.evictExpired(now)
	}
}

// Run evicts expired sessions every interval until ctx is cancelled.
// It blocks; the caller decides where it runs and when it stops.
func (s *SessionStore) Run(ctx context.Context, every time.Duration) {
	t := time.NewTicker(every)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case now := <-t.C:
			s.evictExpired(now)
		}
	}
}

func (s *SessionStore) evictExpired(now time.Time) {
	s.mu.Lock()
	defer s.mu.Unlock()
	for id, sess := range s.sessions {
		if now.After(sess.expires) {
			delete(s.sessions, id)
		}
	}
}

func (s *SessionStore) Put(id, user string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.sessions[id] = session{user: user, expires: time.Now().Add(s.ttl)}
}

// ManagedStore owns its janitor goroutine, so it owes its caller a Close.
type ManagedStore struct {
	*SessionStore
	cancel context.CancelFunc // asks the janitor to return; safe to call twice
	done   chan struct{}      // closed by the janitor as it returns
}

func NewManagedStore(ttl time.Duration) *ManagedStore {
	ctx, cancel := context.WithCancel(context.Background())
	m := &ManagedStore{
		SessionStore: &SessionStore{sessions: make(map[string]session), ttl: ttl},
		cancel:       cancel,
		done:         make(chan struct{}),
	}
	go func() {
		defer close(m.done)
		m.Run(ctx, time.Minute)
	}()
	return m
}

// Close stops the janitor and returns once it has exited.
// It is safe to call more than once.
func (m *ManagedStore) Close() {
	m.cancel()
	<-m.done
}

func heapInUse() uint64 {
	runtime.GC()
	runtime.GC()
	var m runtime.MemStats
	runtime.ReadMemStats(&m)
	return m.HeapAlloc
}

func main() {
	const stores, perStore = 100, 10_000
	h0, g0 := heapInUse(), runtime.NumGoroutine()
	for range stores {
		s := NewSessionStore(time.Hour)
		for i := range perStore {
			s.Put(strconv.Itoa(i), "user")
		}
	}
	h1, g1 := heapInUse(), runtime.NumGoroutine()
	fmt.Printf("habit: %d goroutines, %.1f MiB still reachable after every store was dropped\n",
		g1-g0, float64(h1-h0)/(1<<20))

	for range stores {
		s := NewManagedStore(time.Hour)
		for i := range perStore {
			s.Put(strconv.Itoa(i), "user")
		}
		s.Close()
	}
	h2, g2 := heapInUse(), runtime.NumGoroutine()
	fmt.Printf("fixed: %d goroutines, %.1f MiB still reachable after every store was closed\n",
		g2-g1, float64(h2-h1)/(1<<20))
}
