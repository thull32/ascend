package main

import (
	"errors"
	"fmt"
)

var ErrNotFound = errors.New("job not found")

// get stands for the store: it names the job it could not find.
func get(id string) error {
	return fmt.Errorf("%w: %s", ErrNotFound, id)
}

// parseID stands for the handler's id check: a malformed id names no job.
func parseID(raw string) error {
	if len(raw) != 36 {
		return ErrNotFound
	}
	return nil
}

func status(err error) int {
	switch {
	case err == ErrNotFound:
		return 404
	default:
		return 500
	}
}

func main() {
	fmt.Println(status(parseID("42")), status(get("0190f5c2-0000-7000-8000-000000000001")))
}
