// aux: the v1 rows of json_cost.go alone, built with GOEXPERIMENT=nojsonv2 to measure the old v1 implementation
// Command json_cost_v1 is json_cost.go without encoding/json/v2, so that it
// also builds with GOEXPERIMENT=nojsonv2.
package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"runtime"
	"testing"
	"time"
)

type CreateOrder struct {
	CustomerID string   `json:"customer_id"`
	Items      []Item   `json:"items"`
	Coupon     *string  `json:"coupon"`
	Notes      string   `json:"notes"`
	Tags       []string `json:"tags"`
}

type Item struct {
	SKU      string `json:"sku"`
	Quantity int    `json:"quantity"`
	PriceCts int64  `json:"price_cents"`
}

type Order struct {
	ID         string    `json:"id"`
	CustomerID string    `json:"customer_id"`
	Items      []Item    `json:"items"`
	TotalCts   int64     `json:"total_cents"`
	Status     string    `json:"status"`
	Created    time.Time `json:"created"`
}

var body = []byte(`{"customer_id":"c_7f3a9","items":[{"sku":"TEA-001","quantity":2,"price_cents":1299},{"sku":"MUG-014","quantity":1,"price_cents":899}],"coupon":null,"notes":"leave at the door","tags":["gift","priority"]}`)

func main() {
	var req CreateOrder
	if err := json.Unmarshal(body, &req); err != nil {
		panic(err)
	}
	resp := Order{ID: "o_19a2", CustomerID: req.CustomerID, Items: req.Items, TotalCts: 3497, Status: "pending",
		Created: time.Date(2026, 12, 13, 9, 30, 0, 0, time.UTC)}
	fmt.Printf("%s, request %d bytes\n", runtime.Version(), len(body))
	row := func(name string, f func(b *testing.B)) {
		r := testing.Benchmark(func(b *testing.B) { b.ReportAllocs(); f(b) })
		fmt.Printf("%-40s %6d ns/op %3d allocs/op %5d B/op\n", name, r.NsPerOp(), r.AllocsPerOp(), r.AllocedBytesPerOp())
	}
	row("v1 Unmarshal", func(b *testing.B) {
		for b.Loop() {
			var v CreateOrder
			json.Unmarshal(body, &v)
		}
	})
	row("v1 Decoder, strict, from a reader", func(b *testing.B) {
		for b.Loop() {
			var v CreateOrder
			dec := json.NewDecoder(bytes.NewReader(body))
			dec.DisallowUnknownFields()
			dec.Decode(&v)
			if dec.Decode(&struct{}{}) != io.EOF {
				b.Fatal("trailing data")
			}
		}
	})
	row("v1 Marshal response", func(b *testing.B) {
		for b.Loop() {
			json.Marshal(resp)
		}
	})
}
