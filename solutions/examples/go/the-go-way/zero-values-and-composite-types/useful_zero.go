package main

import (
	"bytes"
	"fmt"
	"strings"
	"sync"
)

// A Tally counts occurrences of keys. Its zero value is an empty tally,
// ready to use, and safe for concurrent use.
type Tally struct {
	mu     sync.Mutex
	counts map[string]int
}

// Add records n more occurrences of key.
func (t *Tally) Add(key string, n int) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.counts == nil {
		t.counts = make(map[string]int) // the only write that needs a made map
	}
	t.counts[key] += n
}

// Count reports how many times key has been added.
func (t *Tally) Count(key string) int {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.counts[key] // reading a nil map is fine: it is empty
}

// A Server holds a Tally as a plain field: nothing to initialise.
type Server struct {
	hits Tally
}

func main() {
	var sb strings.Builder // ready to use
	sb.WriteString("acct-")
	fmt.Fprintf(&sb, "%04d", 7)

	var buf bytes.Buffer // ready to use
	buf.WriteString(sb.String())

	var s Server
	fmt.Println(s.hits.Count("/login"))
	s.hits.Add("/login", 2)
	fmt.Println(buf.String(), s.hits.Count("/login"))
}
