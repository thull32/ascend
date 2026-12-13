package pitfalls

import (
	"sync"
	"testing"
	"testing/synctest"
	"time"
)

// A ticker goroutine the test never stops.
func TestForgetsToStopTheTicker(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		stop := make(chan struct{})
		go func() {
			tick := time.NewTicker(time.Second)
			defer tick.Stop()
			for {
				select {
				case <-tick.C:
				case <-stop:
					return
				}
			}
		}()
		time.Sleep(3 * time.Second)
		// missing: close(stop)
	})
}

// A goroutine waiting on a mutex is not durably blocked.
func TestWaitsBehindAMutex(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		var mu sync.Mutex
		mu.Lock()
		go func() {
			mu.Lock() // not durably blocking: the bubble cannot settle
			defer mu.Unlock()
		}()
		synctest.Wait() // waits for a state that never comes
		mu.Unlock()
	})
}
