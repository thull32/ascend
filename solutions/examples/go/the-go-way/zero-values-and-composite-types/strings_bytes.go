package main

import (
	"fmt"
	"strings"
	"unicode/utf8"
)

func main() {
	s := "café"
	fmt.Println(len(s), utf8.RuneCountInString(s), s[3], s[3:5])
	for i, r := range s {
		fmt.Printf("%d:%c ", i, r)
	}
	fmt.Println()

	var b strings.Builder
	for i := range 3 {
		fmt.Fprintf(&b, "acct-%d;", i)
	}
	fmt.Println(b.String())
}
