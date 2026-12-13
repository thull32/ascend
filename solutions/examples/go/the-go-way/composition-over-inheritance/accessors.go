package main

import (
	"errors"
	"fmt"
)

// Point has no invariant: any pair of coordinates is a point, so its fields
// are exported and there is nothing for a method to protect.
type Point struct {
	X, Y float64
}

// Account has an owner that must never be empty, and every change of owner
// is recorded. The field is unexported so that SetOwner is the only way in.
type Account struct {
	owner   string
	history []string
}

// Owner returns the account's current owner.
func (a *Account) Owner() string { return a.owner }

// SetOwner transfers the account and records the previous owner.
func (a *Account) SetOwner(name string) error {
	if name == "" {
		return errors.New("account: owner must not be empty")
	}
	a.history = append(a.history, a.owner)
	a.owner = name
	return nil
}

func main() {
	p := Point{X: 3, Y: 4}
	p.X++
	fmt.Println(p)

	a := &Account{owner: "ada"}
	if owner := a.Owner(); owner != "grace" {
		fmt.Println(a.SetOwner("grace"), a.Owner(), a.history)
	}
	fmt.Println(a.SetOwner(""))
}
