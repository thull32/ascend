package main

import "fmt"

type Account struct{ Seats int }

func main() {
	accounts := map[string]Account{"ana": {Seats: 1}}
	a := accounts["ana"] // a copy of the value
	a.Seats = 3
	accounts["ana"] = a // write the copy back
	fmt.Println(accounts["ana"].Seats)

	byPtr := map[string]*Account{"ana": {Seats: 1}}
	byPtr["ana"].Seats = 3 // the map holds a pointer; the struct is elsewhere
	fmt.Println(byPtr["ana"].Seats)
}
