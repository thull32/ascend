package main

import "fmt"

type SendError struct{ To string }

func (e *SendError) Error() string { return "cannot send to " + e.To }

// validate returns nil when the address is fine.
func validate(to string) *SendError {
	if to == "" {
		return &SendError{To: to}
	}
	return nil
}

// send converts validate's typed nil into a non-nil error.
func send(to string) error {
	return validate(to)
}

func main() {
	if err := send("ana@example.com"); err != nil {
		fmt.Printf("failed: %v (%T)\n", err, err)
	}
}
