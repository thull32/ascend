package main

import (
	"errors"
	"fmt"
)

type Repo struct {
	owner string
}

func (r *Repo) GetOwner() string { return r.owner }

func (r *Repo) SetOwner(name string) error {
	if name == "" {
		return errors.New("repo: empty owner")
	}
	r.owner = name
	return nil
}

func main() {
	r := &Repo{owner: "ada"}
	fmt.Println(r.SetOwner("grace"), r.GetOwner())
}
