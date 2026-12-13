package main

import (
	"encoding/json"
	"fmt"
)

type Customer struct {
	ID    int64  `json:id`
	Name  string `json:"name"`
	Email string `json:"name"`
	Plan  string `json:"plan,omitmepty"`
}

func main() {
	b, err := json.Marshal(Customer{ID: 1, Name: "Ada", Email: "ada@example.com"})
	fmt.Println(string(b), err)
}
