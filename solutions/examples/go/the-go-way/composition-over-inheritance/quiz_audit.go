package main

import (
	"encoding/json"
	"fmt"
	"time"
)

type Audit struct {
	Actor string    `json:"actor"`
	At    time.Time `json:"at"`
}

type Login struct {
	Audit
	Method string `json:"method"`
}

func main() {
	at := time.Date(2026, 12, 13, 9, 30, 0, 0, time.UTC)
	b, _ := json.Marshal(Login{Audit{"ada", at}, "sso"})
	fmt.Println(string(b))
}
