package exercise

import (
	"context"
	"strings"
	"sync"
)

// Grep starts workers goroutines that read lines from in and send each line
// containing pattern on the returned channel, in no particular order. The
// channel is closed once every worker has returned. When ctx is cancelled,
// every worker returns promptly, whether it is waiting for input or waiting
// to hand over a match.
func Grep(ctx context.Context, in <-chan string, pattern string, workers int) <-chan string {
	out := make(chan string)
	var wg sync.WaitGroup
	for range workers {
		wg.Go(func() {
			for {
				select {
				case <-ctx.Done():
					return
				case line, ok := <-in:
					if !ok {
						return
					}
					if !strings.Contains(line, pattern) {
						continue
					}
					select {
					case out <- line:
					case <-ctx.Done():
						return
					}
				}
			}
		})
	}
	go func() {
		wg.Wait()
		close(out)
	}()
	return out
}
