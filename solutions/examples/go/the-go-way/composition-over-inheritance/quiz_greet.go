package main

import "fmt"

type Base struct{}

func (Base) Name() string    { return "base" }
func (b Base) Greet() string { return "hello from " + b.Name() }

type Child struct{ Base }

func (Child) Name() string { return "child" }

func main() {
	fmt.Println(Child{}.Greet())
}
