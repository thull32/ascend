package main

import (
	"fmt"
	"reflect"
	"time"

	"github.com/google/go-cmp/cmp"
	"github.com/google/go-cmp/cmp/cmpopts"
)

type Range struct {
	Start, End int64
}

type Invoice struct {
	ID      string
	Lines   []string
	Created time.Time
	cache   map[string]int // unexported
}

func main() {
	var none []Range   // what the test wants: nil
	empty := []Range{} // what the code returned
	fmt.Println(reflect.DeepEqual(none, empty))
	fmt.Printf("%v %v\n", none, empty)
	fmt.Print(cmp.Diff(none, empty))
	fmt.Println(cmp.Equal(none, empty, cmpopts.EquateEmpty()))

	want := Invoice{ID: "inv-1", Lines: []string{"a", "b"}}
	got := Invoice{ID: "inv-1", Lines: []string{"b", "a"}, Created: time.Now()}
	fmt.Println(cmp.Equal(want, got,
		cmpopts.IgnoreFields(Invoice{}, "Created"),
		cmpopts.SortSlices(func(a, b string) bool { return a < b }),
		cmpopts.IgnoreUnexported(Invoice{}),
	))

	defer func() { fmt.Println("panic:", recover()) }()
	cmp.Equal(want, got)
}
