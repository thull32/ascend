package main

import "fmt"

type Team struct {
	Name    string
	Seats   int
	Members []string
	Roles   map[string]string
}

// rename gets a copy of the Team; the caller's Name does not change.
func rename(t Team, name string) { t.Name = name }

func main() {
	a := Team{Name: "core", Seats: 3, Members: make([]string, 2, 4), Roles: map[string]string{}}
	a.Members[0], a.Members[1] = "ana", "bo"

	b := a // copies Name, Seats, the slice header and the map handle
	b.Name = "platform"
	b.Seats = 5
	b.Members[0] = "cy"                  // writes the backing array both headers point to
	b.Members = append(b.Members, "dee") // fits in the capacity: writes slot 2, a's length is still 2
	b.Roles["ana"] = "admin"             // one map, two handles
	rename(a, "renamed")

	fmt.Printf("a: %s %d %v %v\n", a.Name, a.Seats, a.Members, a.Roles)
	fmt.Printf("b: %s %d %v %v\n", b.Name, b.Seats, b.Members, b.Roles)
	fmt.Println("a.Members[:3]:", a.Members[:3])
}
