// aux: prints how a 64-bit id survives decoding into any, UseNumber and int64, and encoding with the string option; the lesson shows its output
// Command numbers decodes a 64-bit id three ways: into any (float64), into
// any with UseNumber, and into an int64 field; then encodes it for a
// JavaScript client with and without the string option.
package main

import (
	"encoding/json"
	"fmt"
	"strings"
)

type Event struct {
	ID int64 `json:"id"`
}

type EventForJS struct {
	ID int64 `json:"id,string"`
}

func main() {
	body := `{"id": 9007199254740993}`

	var generic map[string]any
	json.Unmarshal([]byte(body), &generic)
	fmt.Printf("into any:       %T %.0f\n", generic["id"], generic["id"])

	dec := json.NewDecoder(strings.NewReader(body))
	dec.UseNumber()
	var exact map[string]any
	dec.Decode(&exact)
	id, _ := exact["id"].(json.Number).Int64()
	fmt.Printf("with UseNumber: %T %d\n", exact["id"], id)

	var typed Event
	json.Unmarshal([]byte(body), &typed)
	fmt.Printf("into int64:     %d\n", typed.ID)

	a, _ := json.Marshal(typed)
	b, _ := json.Marshal(EventForJS(typed))
	fmt.Printf("encoded:        %s and %s\n", a, b)
}
