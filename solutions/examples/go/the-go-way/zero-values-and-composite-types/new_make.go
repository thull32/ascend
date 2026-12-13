package main

import "fmt"

type Config struct {
	Retries int
	Hosts   []string
}

func main() {
	var c Config                              // a zero Config, ready for later use
	p := &Config{Retries: 3}                  // a pointer to a value whose fields you know
	q := new(Config)                          // a pointer to a zero Config (&Config{} is the same)
	hosts := []string{"db-1", "db-2"}         // a literal: you know the elements
	seen := make(map[string]bool, len(hosts)) // make: a map you will fill
	ids := make([]int, 0, len(hosts))         // make: a slice with a known capacity
	retries := new(5)                         // Go 1.26+: a pointer to an initialised value
	fmt.Println(c, *p, *q, hosts, len(seen), len(ids), cap(ids), *retries)
}
