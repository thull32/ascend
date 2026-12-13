package exercise

// An Allower decides whether one more request may proceed.
type Allower interface {
	Allow() bool
}

// A Window lets at most Limit requests through until it is reset.
type Window struct {
	Limit int
	used  int
}

// Allow reports whether one more request fits, and counts it if so.
func (w *Window) Allow() bool {
	if w.used >= w.Limit {
		return false
	}
	w.used++
	return true
}

// Remaining reports how many more requests the window will allow.
func (w *Window) Remaining() int {
	return w.Limit - w.used
}

// Reset empties the window.
func (w *Window) Reset() {
	w.used = 0
}

// A *Window can be used wherever an Allower is expected.
var _ Allower = (*Window)(nil)

// A Limiter keeps one window per client, each with the same limit.
type Limiter struct {
	limit   int
	windows map[string]*Window
}

// NewLimiter returns a Limiter that allows limit requests per client.
func NewLimiter(limit int) *Limiter {
	return &Limiter{limit: limit, windows: make(map[string]*Window)}
}

// Allow reports whether client may make one more request.
func (l *Limiter) Allow(client string) bool {
	w, ok := l.windows[client]
	if !ok {
		w = &Window{Limit: l.limit}
		l.windows[client] = w
	}
	return w.Allow()
}

// Burst calls a.Allow n times and reports how many calls were allowed.
func Burst(a Allower, n int) int {
	allowed := 0
	for range n {
		if a.Allow() {
			allowed++
		}
	}
	return allowed
}
