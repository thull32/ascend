// Command quiz_render shows a pooled buffer whose bytes are returned to the
// caller: the second render overwrites the first result.
package main

import (
	"bytes"
	"fmt"
	"sync"
)

var bufPool = sync.Pool{New: func() any { return new(bytes.Buffer) }}

func render(name string) []byte {
	buf := bufPool.Get().(*bytes.Buffer)
	defer bufPool.Put(buf)
	buf.Reset()
	buf.WriteString("hello, ")
	buf.WriteString(name)
	return buf.Bytes()
}

func main() {
	a := render("ana")
	render("bob")
	fmt.Printf("%s\n", a) // prints "hello, bob" on one P
}
