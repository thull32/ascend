package main

type Account struct{ Seats int }

func main() {
	accounts := map[string]Account{"ana": {Seats: 1}}
	accounts["ana"].Seats = 3
	p := &accounts["ana"]
	_ = p
}
