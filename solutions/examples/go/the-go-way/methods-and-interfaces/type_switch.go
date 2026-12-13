package main

import "fmt"

type Email struct{ Addr string }
type SMS struct{ Number string }
type Push struct{ DeviceID string }

// recipient is the habit: every new channel means editing this switch,
// and forgetting to is a run-time "unknown", not a compile error.
func recipient(ch any) string {
	switch c := ch.(type) {
	case Email:
		return c.Addr
	case SMS:
		return c.Number
	default:
		return "unknown"
	}
}

// The idiom: the behaviour is a method, and the compiler checks every type.
type channel interface{ Recipient() string }

func (e Email) Recipient() string { return e.Addr }
func (s SMS) Recipient() string   { return s.Number }
func (p Push) Recipient() string  { return p.DeviceID }

func main() {
	fmt.Println(recipient(Push{DeviceID: "d-42"}))
	var c channel = Push{DeviceID: "d-42"}
	fmt.Println(c.Recipient())
}
