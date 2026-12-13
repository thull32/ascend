package main

import "fmt"

type Account struct {
	ID     string
	Seats  int
	Active bool
	Tags   []string
	Limits map[string]int
	Owner  *Account
}

func main() {
	var (
		n   int
		f   float64
		s   string
		b   bool
		p   *int
		sl  []int
		m   map[string]int
		ch  chan int
		fn  func()
		err error
		arr [3]int
		a   Account
	)
	fmt.Printf("%v %v %q %v %v\n", n, f, s, b, p)
	fmt.Println(sl == nil, m == nil, ch == nil, fn == nil, err == nil)
	fmt.Printf("%v\n%+v\n", arr, a)
}
