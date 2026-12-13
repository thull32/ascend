package main

import (
	"errors"
	"fmt"
	"runtime"
	"time"
)

func validate(items []string) error {
	errs := make(chan error)
	for _, it := range items {
		go func() { errs <- check(it) }()
	}
	for range items {
		if err := <-errs; err != nil {
			return err
		}
	}
	return nil
}

func check(s string) error {
	if s == "" {
		return errors.New("empty")
	}
	time.Sleep(time.Millisecond)
	return nil
}

func main() {
	fmt.Println(validate([]string{"", "a", "b", "c"}))
	time.Sleep(10 * time.Millisecond)
	fmt.Println(runtime.NumGoroutine())
}
