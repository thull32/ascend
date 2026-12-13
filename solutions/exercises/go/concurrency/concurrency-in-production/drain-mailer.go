package exercise

import (
	"context"
	"errors"
	"sync"
)

var (
	ErrClosed    = errors.New("mailer: shutting down")
	ErrQueueFull = errors.New("mailer: queue full")
)

type Message struct{ To, Body string }

// Mailer sends messages in the background with a fixed number of workers.
type Mailer struct {
	send func(context.Context, Message) error

	// sendCtx is cancelled only when a Shutdown runs out of time: draining
	// does not interrupt sends in progress.
	sendCtx    context.Context
	cancelSend context.CancelFunc

	done chan struct{} // closed once every worker has returned

	mu     sync.Mutex   // guards closed, and orders Enqueue's send against close(queue)
	closed bool         // set by the first Shutdown
	queue  chan Message // closed by the first Shutdown; workers drain it, then return
}

// NewMailer starts workers that send queued messages with send.
func NewMailer(workers int, send func(context.Context, Message) error) *Mailer {
	ctx, cancel := context.WithCancel(context.Background())
	m := &Mailer{
		send:       send,
		sendCtx:    ctx,
		cancelSend: cancel,
		done:       make(chan struct{}),
		queue:      make(chan Message, 100),
	}
	var wg sync.WaitGroup
	for range workers {
		wg.Go(m.work)
	}
	go func() {
		wg.Wait()
		close(m.done)
	}()
	return m
}

// work sends until the queue is closed and empty.
func (m *Mailer) work() {
	for msg := range m.queue {
		m.send(m.sendCtx, msg) // a failed send is the sender's to log and retry
	}
}

// Enqueue queues msg for sending. It returns ErrQueueFull when the queue is
// full and ErrClosed once Shutdown has been called.
func (m *Mailer) Enqueue(msg Message) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.closed {
		return ErrClosed
	}
	select {
	case m.queue <- msg:
		return nil
	default:
		return ErrQueueFull
	}
}

// Shutdown stops accepting messages, sends every message already queued or
// being sent, and returns nil once the workers have finished. If ctx ends
// first, it cancels the sends still running, waits for the workers to
// return, and returns ctx's error.
func (m *Mailer) Shutdown(ctx context.Context) error {
	// 1. Stop accepting: no Enqueue can send after this, so closing is safe.
	m.mu.Lock()
	if !m.closed {
		m.closed = true
		close(m.queue)
	}
	m.mu.Unlock()

	// 2. Drain: the workers finish what is queued and in flight.
	select {
	case <-m.done:
		return nil
	case <-ctx.Done():
		// 3. Out of time: interrupt the sends, and still wait for the
		//    workers, so that none outlives Shutdown.
		m.cancelSend()
		<-m.done
		return ctx.Err()
	}
}
