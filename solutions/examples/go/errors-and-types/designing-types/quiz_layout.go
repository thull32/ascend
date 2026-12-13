package main

import (
	"fmt"
	"unsafe"
)

type A struct {
	On    bool
	Count int64
	Seen  bool
}

type B struct {
	Count int64
	On    bool
	Seen  bool
}

func main() {
	fmt.Println(unsafe.Sizeof(A{}), unsafe.Sizeof(B{}))
}
