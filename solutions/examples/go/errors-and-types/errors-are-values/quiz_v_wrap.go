package main

import (
	"errors"
	"fmt"
)

var ErrNotFound = errors.New("not found")

func main() {
	err := fmt.Errorf("get user 7: %v", ErrNotFound)
	fmt.Println(errors.Is(err, ErrNotFound), err)
}
