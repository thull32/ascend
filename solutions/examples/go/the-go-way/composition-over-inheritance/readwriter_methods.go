// aux: counts the methods *bufio.ReadWriter gets from its two embedded fields, and the ones it loses to ambiguity; the lesson shows its numbers
package main

import (
	"bufio"
	"fmt"
	"reflect"
)

func names(t reflect.Type) map[string]bool {
	m := map[string]bool{}
	for i := 0; i < t.NumMethod(); i++ {
		m[t.Method(i).Name] = true
	}
	return m
}

func main() {
	r, w, rw := names(reflect.TypeOf(&bufio.Reader{})), names(reflect.TypeOf(&bufio.Writer{})), names(reflect.TypeOf(&bufio.ReadWriter{}))
	fmt.Println(len(r), len(w), len(rw))
	for n := range r {
		if w[n] {
			fmt.Println("both:", n, "promoted:", rw[n])
		}
	}
}
