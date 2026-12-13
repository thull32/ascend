// Command lines_idiom fixes the opening habit twice: first as a channel
// generator that closes its output and stops when told to, then as an
// iterator that needs no goroutine at all.
package main

import (
	"bufio"
	"fmt"
	"io"
	"iter"
	"strings"
)

// lines sends each line of r on the returned channel and closes it after the
// last one. It stops early, and still closes, when done is closed.
func lines(done <-chan struct{}, r io.Reader) <-chan string {
	out := make(chan string)
	go func() {
		defer close(out)
		sc := bufio.NewScanner(r)
		for sc.Scan() {
			select {
			case out <- sc.Text():
			case <-done:
				return
			}
		}
	}()
	return out
}

// Lines yields each line of r. The scan runs in the caller's goroutine, one
// line per loop iteration, and stops when the caller's loop stops.
func Lines(r io.Reader) iter.Seq[string] {
	return func(yield func(string) bool) {
		sc := bufio.NewScanner(r)
		for sc.Scan() {
			if !yield(sc.Text()) {
				return
			}
		}
	}
}

func main() {
	conf := "host=db1\nport=5432\n\n# replica\nhost=db2\n"

	done := make(chan struct{})
	defer close(done)
	n := 0
	for line := range lines(done, strings.NewReader(conf)) {
		fmt.Printf("%q ", line)
		n++
	}
	fmt.Println(n, "lines")

	for line := range Lines(strings.NewReader(conf)) {
		if strings.HasPrefix(line, "#") {
			break // the scan stops here; nothing is left running
		}
		fmt.Printf("%q ", line)
	}
	fmt.Println()
}
