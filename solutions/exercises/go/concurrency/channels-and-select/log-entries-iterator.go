package exercise

import (
	"bufio"
	"io"
	"iter"
	"strings"
)

type entry struct {
	Level   string
	Message string
}

// entries yields the entries of r one line at a time. The scan runs in the
// caller's goroutine and stops as soon as the caller's loop does.
func entries(r io.Reader) iter.Seq[entry] {
	return func(yield func(entry) bool) {
		sc := bufio.NewScanner(r)
		for sc.Scan() {
			level, msg, _ := strings.Cut(sc.Text(), " ")
			if !yield(entry{level, msg}) {
				return
			}
		}
	}
}

// FirstErrors returns the messages of the first n ERROR lines in the log r,
// reading no more of r than it needs to find them.
func FirstErrors(r io.Reader, n int) []string {
	if n <= 0 {
		return nil
	}
	var msgs []string
	for e := range entries(r) {
		if e.Level != "ERROR" {
			continue
		}
		msgs = append(msgs, e.Message)
		if len(msgs) == n {
			break
		}
	}
	return msgs
}
