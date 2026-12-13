// Command optional compares three shapes for a PATCH body: plain fields,
// pointer fields and a small Optional[T], decoding the same four bodies into
// each and printing what each can tell apart.
package main

import (
	"encoding/json"
	"fmt"
)

type PlainPatch struct {
	Nickname string `json:"nickname"`
	Age      int    `json:"age"`
}

type PointerPatch struct {
	Nickname *string `json:"nickname"`
	Age      *int    `json:"age"`
}

// Optional records whether a JSON member was present, and whether it was null.
type Optional[T any] struct {
	Set   bool // the member was in the body
	Null  bool // its value was null
	Value T
}

// UnmarshalJSON is only called when the member is present, which is what
// lets Set tell an absent member from one sent as null.
func (o *Optional[T]) UnmarshalJSON(b []byte) error {
	o.Set = true
	if string(b) == "null" {
		o.Null = true
		return nil
	}
	return json.Unmarshal(b, &o.Value)
}

type OptionalPatch struct {
	Nickname Optional[string] `json:"nickname"`
	Age      Optional[int]    `json:"age"`
}

func show[T any](p *T) string {
	switch v := any(p).(type) {
	case *PointerPatch:
		return fmt.Sprintf("nickname=%s age=%s", ptr(v.Nickname), ptr(v.Age))
	case *OptionalPatch:
		return fmt.Sprintf("nickname=%s age=%s", opt(v.Nickname), opt(v.Age))
	}
	return fmt.Sprintf("%+v", *p)
}

func ptr[T any](p *T) string {
	if p == nil {
		return "nil"
	}
	return fmt.Sprint(*p)
}

func opt[T any](o Optional[T]) string {
	switch {
	case !o.Set:
		return "absent"
	case o.Null:
		return "null"
	}
	return fmt.Sprint(o.Value)
}

func main() {
	for _, body := range []string{`{}`, `{"age": 0}`, `{"nickname": null}`, `{"nickname": "", "age": 37}`} {
		var a PlainPatch
		var b PointerPatch
		var c OptionalPatch
		json.Unmarshal([]byte(body), &a)
		json.Unmarshal([]byte(body), &b)
		json.Unmarshal([]byte(body), &c)
		fmt.Printf("%s\n  plain:    %s\n  pointer:  %s\n  optional: %s\n", body, show(&a), show(&b), show(&c))
	}
}
