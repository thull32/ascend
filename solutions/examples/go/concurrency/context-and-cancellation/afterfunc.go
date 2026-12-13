// Command afterfunc stops a Read that takes no context: context.AfterFunc
// sets a deadline in the past on the connection when the context is done.
// Without it the same Read is still blocked a second later.
package main

import (
	"context"
	"fmt"
	"net"
	"time"
)

// readFrom reads from conn until data arrives or ctx is done. It follows the
// context package's own AfterFunc example.
func readFrom(ctx context.Context, conn net.Conn, b []byte) (int, error) {
	stopped := make(chan struct{})
	stop := context.AfterFunc(ctx, func() {
		conn.SetReadDeadline(time.Now()) // wakes the blocked Read with a timeout error
		close(stopped)
	})
	n, err := conn.Read(b)
	if !stop() {
		// The AfterFunc ran (or is running): wait for it, clear the deadline
		// so the connection stays usable, and report why the read stopped.
		<-stopped
		conn.SetReadDeadline(time.Time{})
		return n, ctx.Err()
	}
	return n, err
}

func main() {
	client, server := net.Pipe() // the server never writes
	defer client.Close()
	defer server.Close()
	b := make([]byte, 512)

	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	start := time.Now()
	_, err := readFrom(ctx, client, b)
	fmt.Printf("readFrom returned after %v: %v\n", time.Since(start).Round(time.Millisecond), err)

	done := make(chan error, 1)
	go func() {
		_, err := client.Read(b) // a plain Read: no context, no deadline
		done <- err
	}()
	select {
	case err := <-done:
		fmt.Println("plain Read returned:", err)
	case <-time.After(time.Second):
		fmt.Println("plain Read: still blocked after 1s")
	}
}
