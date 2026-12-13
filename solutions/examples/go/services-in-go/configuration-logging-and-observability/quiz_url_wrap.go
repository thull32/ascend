package main

import (
	"fmt"
	"net/url"
	"os"
)

func databaseURL(getenv func(string) string) (*url.URL, error) {
	u, err := url.Parse(getenv("DATABASE_URL"))
	if err != nil {
		return nil, fmt.Errorf("DATABASE_URL: %w", err)
	}
	return u, nil
}

func main() {
	if _, err := databaseURL(os.Getenv); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(2)
	}
}
