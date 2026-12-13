package exercise

import (
	"sync"
	"time"
)

// Rates holds currency exchange rates and refreshes them in the background.
type Rates struct {
	fetch func() (map[string]float64, error)
	mu    sync.Mutex
	rates map[string]float64

	stop      chan struct{} // closed by Close: tells the refresher to return
	done      chan struct{} // closed by the refresher as it returns
	closeOnce sync.Once     // only the first Close closes stop
}

// NewRates fetches the rates once, then refreshes them every interval until
// Close is called. A failed refresh keeps the previous rates.
func NewRates(fetch func() (map[string]float64, error), every time.Duration) (*Rates, error) {
	m, err := fetch()
	if err != nil {
		return nil, err
	}
	r := &Rates{
		fetch: fetch,
		rates: m,
		stop:  make(chan struct{}),
		done:  make(chan struct{}),
	}
	go r.refresh(every)
	return r, nil
}

// refresh is owned by Rates: it runs until stop is closed, and closes done
// on its way out so that Close can wait for it.
func (r *Rates) refresh(every time.Duration) {
	defer close(r.done)
	t := time.NewTicker(every)
	defer t.Stop()
	for {
		select {
		case <-r.stop:
			return
		case <-t.C:
			if m, err := r.fetch(); err == nil {
				r.mu.Lock()
				r.rates = m
				r.mu.Unlock()
			}
		}
	}
}

// Get returns the latest rate for a currency code.
func (r *Rates) Get(code string) (float64, bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	rate, ok := r.rates[code]
	return rate, ok
}

// Close stops the background refresh and returns once it has stopped.
// It is safe to call more than once.
func (r *Rates) Close() {
	r.closeOnce.Do(func() { close(r.stop) })
	<-r.done
}
