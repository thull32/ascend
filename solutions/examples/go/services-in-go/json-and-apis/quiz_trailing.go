// Command quiz_trailing decodes a body that holds two JSON values.
package main

import (
	"encoding/json"
	"fmt"
	"strings"
)

func main() {
	body := strings.NewReader(`{"amount": 10} {"amount": 99999}`)
	var req struct {
		Amount int `json:"amount"`
	}
	err := json.NewDecoder(body).Decode(&req)
	fmt.Println(req.Amount, err)
}
