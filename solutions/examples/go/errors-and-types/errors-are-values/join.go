// Command join validates a configuration and reports every problem at once with errors.Join.
package main

import (
	"errors"
	"fmt"
)

var ErrMissing = errors.New("missing")

type Config struct {
	Addr     string
	Replicas int
}

func (c Config) Validate() error {
	var errs []error
	if c.Addr == "" {
		errs = append(errs, fmt.Errorf("addr: %w", ErrMissing))
	}
	if c.Replicas < 1 {
		errs = append(errs, fmt.Errorf("replicas: %d is below 1", c.Replicas))
	}
	return errors.Join(errs...) // nil when errs is empty
}

func main() {
	err := Config{Replicas: 0}.Validate()
	fmt.Println(err)
	fmt.Println(errors.Is(err, ErrMissing), errors.Unwrap(err) == nil)
	fmt.Println(Config{Addr: ":8080", Replicas: 3}.Validate() == nil)
}
