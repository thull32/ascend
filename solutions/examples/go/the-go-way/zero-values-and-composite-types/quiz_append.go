package main

import "fmt"

func main() {
	base := make([]string, 2, 3)
	base[0], base[1] = "git", "commit"
	a := append(base, "-m")
	b := append(base, "--amend")
	fmt.Println(a[2], b[2])
}
