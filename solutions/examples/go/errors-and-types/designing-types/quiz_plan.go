package main

import (
	"encoding/json"
	"fmt"
)

type Plan int

const (
	Free Plan = iota
	Pro
	Team
)

type Account struct {
	Name string `json:"name"`
	Plan Plan   `json:"plan"`
}

func main() {
	var a Account
	err := json.Unmarshal([]byte(`{"name": "acme", "plan": 7}`), &a)
	fmt.Println(a.Plan == Free, a.Plan, err)
}
