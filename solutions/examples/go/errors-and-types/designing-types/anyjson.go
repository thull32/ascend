package main

import (
	"encoding/json"
	"fmt"
)

type Meta struct {
	OrderID int64 `json:"order_id"`
}

func main() {
	payload := []byte(`{"order_id": 9007199254740993, "gift": true}`)

	var loose map[string]any
	_ = json.Unmarshal(payload, &loose)
	id, ok := loose["order_id"].(int64) // every read is an assertion
	fmt.Println(id, ok, loose["order_id"])
	fmt.Printf("%.0f\n", loose["order_id"].(float64))

	var typed Meta
	_ = json.Unmarshal(payload, &typed)
	fmt.Println(typed.OrderID)
}
