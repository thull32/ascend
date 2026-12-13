package wgt

import (
	"sync"
	"time"
)

// waitTimeout is the shape to avoid: when it gives up, the goroutine it
// started is still blocked in Wait, and so is everything Wait is waiting for.
func waitTimeout(wg *sync.WaitGroup, d time.Duration) bool {
	done := make(chan struct{})
	go func() {
		wg.Wait()
		close(done)
	}()
	select {
	case <-done:
		return true
	case <-time.After(d):
		return false
	}
}

var _ = waitTimeout
