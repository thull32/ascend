package main

import (
	"bufio"
	"fmt"
	"io"
	"iter"
	"strings"
)

// Lines yields the lines read from r. It is single-use: r is consumed by the
// first loop, and a second loop over the same Seq finds nothing.
func Lines(r io.Reader) iter.Seq[string] {
	sc := bufio.NewScanner(r)
	return func(yield func(string) bool) {
		for sc.Scan() {
			if !yield(sc.Text()) {
				return
			}
		}
	}
}

func main() {
	lines := Lines(strings.NewReader("id,total\n1,900\n2,400\n"))
	count := 0
	for range lines {
		count++
	}
	var header string
	for l := range lines {
		header = l
		break
	}
	fmt.Printf("%d lines, header %q\n", count, header)
}
