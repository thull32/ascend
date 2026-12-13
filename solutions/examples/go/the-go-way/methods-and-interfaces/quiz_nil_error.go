package main

import "fmt"

type ValidationError struct{ Field string }

func (e *ValidationError) Error() string { return e.Field + " is invalid" }

func check(name string) *ValidationError {
	if name == "" {
		return &ValidationError{Field: "name"}
	}
	return nil
}

func register(name string) error {
	return check(name)
}

func main() {
	err := register("ana")
	fmt.Println(err == nil, err)
}
