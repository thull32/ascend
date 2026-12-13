package main

import (
	"fmt"
	"slices"
)

type Session struct{ User string }

func main() {
	all := []*Session{{"ana"}, {"bo"}, {"cy"}}
	active := slices.Delete(all, 0, 1) // drop ana's session

	fmt.Println(len(active), active[0].User, active[1].User)
	fmt.Println(all[2] == nil) // the vacated slot was zeroed
	fmt.Println(all[2].User)   // code still holding the old slice
}
