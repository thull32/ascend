package main

import "fmt"

type Order struct {
	ID    string
	Items []string
}

func main() {
	o := Order{ID: "A-1", Items: []string{"keyboard"}}
	c := o
	c.ID = "A-2"
	c.Items[0] = "mouse"
	fmt.Println(o.ID, o.Items[0])
}
