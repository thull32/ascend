package main

import (
	"fmt"
	"io"
	"os"
	"strings"
)

// countingWriter counts the bytes written through it.
type countingWriter struct{ n int }

func (c *countingWriter) Write(p []byte) (int, error) {
	c.n += len(p)
	return len(p), nil
}

func main() {
	var w io.Writer = os.Stdout
	if sw, ok := w.(io.StringWriter); ok { // comma-ok: a missing method is not a panic
		sw.WriteString("os.Stdout can write strings directly\n")
	}

	var cw countingWriter
	w = &cw
	_, ok := w.(io.StringWriter)
	fmt.Println("countingWriter is a StringWriter:", ok)
	io.WriteString(w, "hello") // falls back to Write([]byte("hello"))
	fmt.Println(cw.n)

	var r io.Reader = strings.NewReader("x")
	f := r.(*os.File) // the one-result form panics on the wrong type
	_ = f
}
