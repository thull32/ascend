package main

import (
	"encoding/json"
	jsonv2 "encoding/json/v2"
	"fmt"
	"reflect"
)

type Page struct {
	Items []string `json:"items"`
}

func main() {
	var nilItems []string    // nil: no backing array
	emptyItems := []string{} // empty: a backing array of length 0

	// What does not differ:
	fmt.Println(len(nilItems), len(emptyItems))
	fmt.Println(append(nilItems, "a"), append(emptyItems, "a"))
	for range nilItems {
		fmt.Println("never runs")
	}
	fmt.Println(nilItems, emptyItems)

	// What does:
	fmt.Println(nilItems == nil, emptyItems == nil)
	a, _ := json.Marshal(Page{Items: nilItems})
	b, _ := json.Marshal(Page{Items: emptyItems})
	fmt.Println(string(a), string(b))
	fmt.Println(reflect.DeepEqual(nilItems, emptyItems))

	// encoding/json/v2 (Go 1.27) marshals both as an empty array.
	c, _ := jsonv2.Marshal(Page{Items: nilItems})
	fmt.Println(string(c))
}
