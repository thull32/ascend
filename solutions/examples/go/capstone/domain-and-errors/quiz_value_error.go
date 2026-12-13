package main

import (
	"errors"
	"fmt"
)

// A ValidationError reports a request that breaks one of the API's rules.
type ValidationError struct {
	Field, Reason string
}

func (e ValidationError) Error() string { return e.Field + ": " + e.Reason }

func invalid(field, reason string) error {
	return ValidationError{Field: field, Reason: reason}
}

// status is the HTTP layer's mapping, as milestone 2 writes it.
func status(err error) int {
	if _, ok := errors.AsType[*ValidationError](err); ok {
		return 400
	}
	return 500
}

func main() {
	err := fmt.Errorf("enqueue: %w", invalid("queue", `"Emails" is not a queue name`))
	fmt.Println(status(err), err)
}
