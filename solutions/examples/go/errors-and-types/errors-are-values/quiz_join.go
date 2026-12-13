package main

import (
	"errors"
	"fmt"
)

var (
	ErrA = errors.New("a")
	ErrB = errors.New("b")
)

func main() {
	err := errors.Join(ErrA, fmt.Errorf("step 2: %w", ErrB))
	fmt.Println(errors.Is(err, ErrB), errors.Unwrap(err) == nil)
}
