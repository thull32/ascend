package main

import (
	"bytes"
	"encoding/json"
	jsonv2 "encoding/json/v2"
	"fmt"
)

type enqueueRequest struct {
	Payload json.RawMessage `json:"payload"`
}

func main() {
	body := []byte(`{"payload": {}, "Payload": {"admin": true}}`)

	var v1 enqueueRequest
	dec := json.NewDecoder(bytes.NewReader(body))
	dec.DisallowUnknownFields()
	err := dec.Decode(&v1)
	fmt.Printf("v1: %s %v\n", v1.Payload, err)

	var v2 enqueueRequest
	err = jsonv2.Unmarshal(body, &v2, jsonv2.RejectUnknownMembers(true))
	fmt.Printf("v2: %v\n", err)
}
