package main

import "fmt"

type Customer struct{ ID, Name string }

type Shipment struct{ ID, Carrier string }

type Order struct {
	Customer
	Shipment
}

func main() {
	o := Order{Customer{"c-17", "Ada"}, Shipment{"s-204", "DHL"}}
	fmt.Println(o.Name, o.Carrier)
	fmt.Println(o.ID)
}
