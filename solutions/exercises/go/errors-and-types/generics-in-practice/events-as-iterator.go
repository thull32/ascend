package exercise

import "iter"

// Event is one entry in an audit log.
type Event struct {
	ID   int
	Kind string
}

// Events yields every event in the audit log, in order. fetch(page) returns
// the events on that page, counting from 0; an empty page means the log has
// ended. Pages are fetched only as the caller's loop reaches them.
func Events(fetch func(page int) []Event) iter.Seq[Event] {
	return func(yield func(Event) bool) {
		for page := 0; ; page++ {
			events := fetch(page)
			if len(events) == 0 {
				return
			}
			for _, e := range events {
				if !yield(e) {
					return
				}
			}
		}
	}
}
