// Command quiz_nil encodes a response built from a filter that matched nothing.
package main

import (
	"encoding/json"
	"fmt"
	"strings"
)

type Page struct {
	Items []string `json:"items"`
}

func matching(all []string, prefix string) []string {
	var out []string
	for _, s := range all {
		if strings.HasPrefix(s, prefix) {
			out = append(out, s)
		}
	}
	return out
}

func main() {
	b, _ := json.Marshal(Page{Items: matching([]string{"tea", "toast"}, "z")})
	fmt.Println(string(b))
}
