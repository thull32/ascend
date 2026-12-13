package main

import "fmt"

func main() {
	var roles map[string]string // nil: a handle to no table

	fmt.Printf("%q %d\n", roles["ana"], len(roles)) // reads see an empty map
	for user := range roles {
		fmt.Println(user) // never runs
	}
	delete(roles, "ana") // a no-op

	roles["ana"] = "admin" // a write needs a table
}
