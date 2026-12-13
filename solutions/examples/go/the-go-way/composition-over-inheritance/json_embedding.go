package main

import (
	"encoding/json"
	"fmt"
	"time"
)

// Deploy embeds time.Time to get Before, After and Format "for free".
type Deploy struct {
	time.Time
	Service string `json:"service"`
	Version string `json:"version"`
}

type Customer struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}

type Shipment struct {
	ID      string `json:"id"`
	Carrier string `json:"carrier"`
}

// Order embeds two types that both have an ID field.
type Order struct {
	Customer
	Shipment
}

func main() {
	at := time.Date(2026, 12, 13, 9, 30, 0, 0, time.UTC)
	b, _ := json.Marshal(Deploy{Time: at, Service: "api", Version: "v2.3.1"})
	fmt.Println(string(b))

	b, _ = json.Marshal(Order{Customer{"c-17", "Ada"}, Shipment{"s-204", "DHL"}})
	fmt.Println(string(b))
}
