// Command recover_state shows what a recover at a boundary does not restore:
// an invariant half-updated when the panic hit, and a lock it never released.
// Pass "defer" to release the lock with defer.
package main

import (
	"fmt"
	"os"
	"sync"
)

type Ledger struct {
	mu       sync.Mutex
	balances []int // invariant: the balances always sum to 150
}

func (l *Ledger) Transfer(from, to, amount int) {
	l.mu.Lock()
	l.balances[from] -= amount
	l.balances[to] += amount // panics when to is out of range, after the debit
	l.mu.Unlock()
}

func (l *Ledger) TransferDeferred(from, to, amount int) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.balances[from] -= amount
	l.balances[to] += amount
}

func (l *Ledger) Total() int {
	l.mu.Lock()
	defer l.mu.Unlock()
	total := 0
	for _, b := range l.balances {
		total += b
	}
	return total
}

// handle is the boundary: one request's panic becomes that request's error.
func handle(req func()) (err error) {
	defer func() {
		if p := recover(); p != nil {
			err = fmt.Errorf("request panicked: %v", p)
		}
	}()
	req()
	return nil
}

func main() {
	l := &Ledger{balances: []int{100, 50}}
	transfer := l.Transfer
	if len(os.Args) > 1 && os.Args[1] == "defer" {
		transfer = l.TransferDeferred
	}
	fmt.Println(handle(func() { transfer(0, 2, 30) })) // bug: account 2 does not exist
	fmt.Println("total:", l.Total())
}
