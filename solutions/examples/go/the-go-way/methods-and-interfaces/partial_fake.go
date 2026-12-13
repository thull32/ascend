package main

import (
	"errors"
	"fmt"
)

type User struct{ ID, Name string }

// UserStore is a wide interface that a dependency, not you, defined.
type UserStore interface {
	User(id string) (User, error)
	Save(u User) error
	Delete(id string) error
	List() ([]User, error)
}

// fullDisk embeds the interface, so it has every method; it overrides only
// Save. Calling any other method dereferences the nil embedded value.
type fullDisk struct{ UserStore }

func (fullDisk) Save(User) error { return errors.New("disk full") }

func rename(s UserStore, u User, name string) error {
	u.Name = name
	return s.Save(u)
}

func main() {
	fmt.Println(rename(fullDisk{}, User{ID: "u1"}, "Ana"))
}
