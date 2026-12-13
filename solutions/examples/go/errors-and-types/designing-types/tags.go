package main

import (
	"encoding/json"
	"fmt"
	"reflect"
	"time"
)

// LineItem is the JSON the orders API sends and receives.
type LineItem struct {
	SKU       int64     `json:"sku,string"`         // JavaScript cannot hold every int64: send it quoted
	Qty       int       `json:"qty,omitempty"`      // trap: a real 0 disappears
	Note      string    `json:"note,omitempty"`     // fine: "" means "no note"
	Added     time.Time `json:"added,omitempty"`    // trap: a struct is never "empty"
	Refunded  time.Time `json:"refunded,omitzero"`  // Go 1.24: omitted when IsZero
	CostCents int64     `json:"-"`                  // never on the wire
	Discount  *int      `json:"discount,omitempty"` // nil: not given; 0: no discount
}

func main() {
	b, _ := json.Marshal(LineItem{SKU: 9007199254740993, Qty: 0, CostCents: 120})
	fmt.Println(string(b))

	field, _ := reflect.TypeFor[LineItem]().FieldByName("Qty")
	fmt.Printf("%q -> %q\n", field.Tag, field.Tag.Get("json"))
}
