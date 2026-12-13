package main

import (
	"encoding/json"
	"fmt"
)

type Config struct {
	Port int `json:"port"`
}

// Decode parses data as JSON into a new T.
func Decode[T any](data []byte) (T, error) {
	var v T
	err := json.Unmarshal(data, &v)
	return v, err
}

func main() {
	cfg, err := Decode([]byte(`{"port": 8080}`))
	fmt.Println(cfg, err)
}
