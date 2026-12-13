// Command goroutine_panic shows that recover only catches a panic in its own
// goroutine: the port's Deactivate, made concurrent, takes the process down.
package main

import (
	"fmt"
	"sync"
)

type AccountNotFoundError struct{ AccountId string }

func (e AccountNotFoundError) Error() string { return "account " + e.AccountId + " not found" }

var active = map[string]bool{"acct-1": true, "acct-2": true}

// get panics as the port's Get did; the goroutines only read the map.
func get(id string) bool {
	if _, ok := active[id]; !ok {
		panic(AccountNotFoundError{AccountId: id})
	}
	return active[id]
}

// DeactivateAll looks like Python's try/except around a thread pool.
func DeactivateAll(ids []string) (err error) {
	defer func() {
		if r := recover(); r != nil {
			err = r.(AccountNotFoundError) // never runs: the panic is in another goroutine
		}
	}()
	var wg sync.WaitGroup
	for _, id := range ids {
		wg.Go(func() { get(id) })
	}
	wg.Wait()
	return nil
}

func main() {
	fmt.Println(DeactivateAll([]string{"acct-1", "acct-9"}))
}
