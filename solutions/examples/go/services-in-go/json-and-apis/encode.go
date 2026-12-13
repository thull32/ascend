// Command encode prints what encoding/json (v1) does with the values a
// response most often contains: nil and empty slices, maps, HTML in strings,
// times, durations, an enum, and omitempty against omitzero.
package main

import (
	"encoding/json"
	"fmt"
	"os"
	"time"
)

type Status int

const (
	StatusActive Status = iota + 1
	StatusSuspended
)

var statusNames = map[Status]string{StatusActive: "active", StatusSuspended: "suspended"}

// MarshalText makes Status a string in JSON, in map keys too.
func (s Status) MarshalText() ([]byte, error) {
	name, ok := statusNames[s]
	if !ok {
		return nil, fmt.Errorf("invalid status %d", int(s))
	}
	return []byte(name), nil
}

// UnmarshalText accepts only the names MarshalText produces.
func (s *Status) UnmarshalText(b []byte) error {
	for k, v := range statusNames {
		if v == string(b) {
			*s = k
			return nil
		}
	}
	return fmt.Errorf("invalid status %q", b)
}

type Account struct {
	Tags      []string       `json:"tags"`
	Roles     []string       `json:"roles"`
	Quota     map[string]int `json:"quota"`
	Bio       string         `json:"bio"`
	Status    Status         `json:"status"`
	Created   time.Time      `json:"created"`
	Deleted   time.Time      `json:"deleted,omitempty"`
	Suspended time.Time      `json:"suspended,omitzero"`
	Timeout   time.Duration  `json:"timeout"`
	ByStatus  map[Status]int `json:"by_status"`
}

func main() {
	var tags []string // nil: nobody appended
	a := Account{
		Tags:     tags,
		Roles:    []string{},
		Quota:    map[string]int{"storage": 10, "api": 1000, "seats": 5},
		Bio:      "<script>alert(1)</script> & co",
		Status:   StatusActive,
		Created:  time.Date(2026, 12, 13, 9, 30, 0, 0, time.UTC),
		Timeout:  1500 * time.Millisecond,
		ByStatus: map[Status]int{StatusSuspended: 2, StatusActive: 40},
	}
	enc := json.NewEncoder(os.Stdout)
	enc.SetIndent("", "  ")
	enc.Encode(a)

	var s Status
	fmt.Println(json.Unmarshal([]byte(`"deleted"`), &s))
}
