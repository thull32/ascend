// Command once initialises a value lazily, once, for any number of goroutines.
package main

import (
	"errors"
	"fmt"
	"regexp"
	"strings"
	"sync"
)

// The habit: a nil check. Two goroutines can both see nil and both build,
// and a reader can see the pointer without seeing what it points to.
var badRules *regexp.Regexp

func rulesHabit() *regexp.Regexp {
	if badRules == nil { // a data race on first use
		badRules = regexp.MustCompile(`^/(admin|internal)/`)
	}
	return badRules
}

// sync.OnceValue (Go 1.21) runs the function on the first call, makes every
// concurrent caller wait for it, and returns the same value afterwards.
var adminPaths = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`^/(admin|internal)/`)
})

// sync.OnceValues does the same for a value and an error. The error is
// remembered too: a failure on first use is the answer forever.
var blocklist = sync.OnceValues(func() (map[string]bool, error) {
	raw := "203.0.113.7,198.51.100.23"
	if raw == "" {
		return nil, errors.New("blocklist: empty")
	}
	m := map[string]bool{}
	for _, ip := range strings.Split(raw, ",") {
		m[ip] = true
	}
	return m, nil
})

func Allowed(path, ip string) (bool, error) {
	blocked, err := blocklist()
	if err != nil {
		return false, err
	}
	return !adminPaths().MatchString(path) && !blocked[ip], nil
}

func main() {
	fmt.Println(rulesHabit().MatchString("/admin/users"))
	var wg sync.WaitGroup
	for _, ip := range []string{"192.0.2.1", "203.0.113.7"} {
		wg.Go(func() {
			ok, err := Allowed("/reports", ip)
			fmt.Println(ip, ok, err)
		})
	}
	wg.Wait()
}
