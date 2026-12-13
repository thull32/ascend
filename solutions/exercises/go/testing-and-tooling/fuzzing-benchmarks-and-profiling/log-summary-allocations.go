package exercise

import (
	"strconv"
	"strings"
)

// Summary counts the responses in a batch of access-log lines.
type Summary struct {
	ByClass   [6]int // ByClass[2] counts 2xx responses, ByClass[5] 5xx; index 0 is unused
	Bytes     int    // total response bytes of the well-formed lines
	Malformed int    // lines that are not "METHOD PATH STATUS BYTES"
}

// Summarize reads lines of the form "GET /items 200 1532": four fields
// separated by single spaces, a status from 100 to 599 and a byte count
// of zero or more. Any other line is counted as malformed.
func Summarize(lines []string) Summary {
	var s Summary
	for _, line := range lines {
		status, size, ok := parse(line)
		if !ok {
			s.Malformed++
			continue
		}
		s.ByClass[status/100]++
		s.Bytes += size
	}
	return s
}

// parse splits one line with strings.Cut, which returns substrings of line
// and so allocates nothing.
func parse(line string) (status, size int, ok bool) {
	method, rest, ok1 := strings.Cut(line, " ")
	path, rest, ok2 := strings.Cut(rest, " ")
	code, bytes, ok3 := strings.Cut(rest, " ")
	if !ok1 || !ok2 || !ok3 || method == "" || path == "" || strings.Contains(bytes, " ") {
		return 0, 0, false
	}
	status, err := strconv.Atoi(code)
	if err != nil || status < 100 || status > 599 {
		return 0, 0, false
	}
	size, err = strconv.Atoi(bytes)
	if err != nil || size < 0 {
		return 0, 0, false
	}
	return status, size, true
}
