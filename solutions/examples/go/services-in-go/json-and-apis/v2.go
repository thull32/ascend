// aux: runs the opening bodies and awkward values through encoding/json/v2; the lesson shows its output
// Command v2 runs the opening's bodies, and the encode example's awkward
// values, through encoding/json/v2 (Go 1.27) and prints what changed.
package main

import (
	"errors"
	"fmt"
	"strings"
	"time"

	json "encoding/json/v2"
)

type UpdateUser struct {
	Name  string `json:"name"`
	Email string `json:"email"`
	Age   int    `json:"age"`
}

func main() {
	for _, body := range []string{
		`{"agee": 37}`,
		`{"NAME": "Ada", "nAmE": "Mallory"}`,
		`{"name": "Ada", "name": "Mallory"}`,
		`{"age": 37}{"name": "ignored"}`,
		`{"age": "37"}`,
	} {
		var req UpdateUser
		err := json.UnmarshalRead(strings.NewReader(body), &req, json.RejectUnknownMembers(true))
		fmt.Printf("%-36s -> %+v err=%v\n", body, req, err)
		if errors.Is(err, json.ErrUnknownName) {
			fmt.Println("    errors.Is(err, json.ErrUnknownName): true")
		}
	}

	type Out struct {
		Tags    []string      `json:"tags"`
		Bio     string        `json:"bio"`
		Timeout time.Duration `json:"timeout"`
	}
	b, err := json.Marshal(Out{Bio: "<b>&</b>", Timeout: time.Second})
	fmt.Printf("marshal: %s err=%v\n", b, err)
}
