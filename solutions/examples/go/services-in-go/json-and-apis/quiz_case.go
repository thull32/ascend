// Command quiz_case decodes an object whose member names differ only in case.
package main

import (
	"encoding/json"
	"fmt"
)

type Transfer struct {
	To     string `json:"to"`
	Amount int    `json:"amount"`
}

func main() {
	var t Transfer
	err := json.Unmarshal([]byte(`{"to": "alice", "TO": "mallory", "amount": 10}`), &t)
	fmt.Println(t.To, err)
}
