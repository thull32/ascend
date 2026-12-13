// Command nocopy marks a type that holds no lock as not copyable, so that go
// vet's copylocks check reports copies of it.
package main

import "fmt"

// noCopy may be embedded in a struct that must not be copied after first
// use. It has no effect at run time; go vet's copylocks check recognises the
// Lock and Unlock methods.
type noCopy struct{}

func (*noCopy) Lock()   {}
func (*noCopy) Unlock() {}

// Ring is a fixed-size buffer that its owner fills in place.
type Ring struct {
	_    noCopy
	buf  []int
	next int
}

func (r *Ring) Push(v int) {
	r.buf[r.next] = v
	r.next = (r.next + 1) % len(r.buf)
}

func main() {
	r := Ring{buf: make([]int, 4)}
	saved := r // a copy shares buf but not next
	r.Push(1)
	saved.Push(2) // overwrites the 1
	fmt.Println(r.buf)
}
