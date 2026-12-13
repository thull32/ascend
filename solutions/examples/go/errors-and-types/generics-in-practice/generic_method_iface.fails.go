package main

import "fmt"

type Celsius float64

type Thermometer struct{ c Celsius }

// Read converts the reading to whatever float type the caller wants.
func (t Thermometer) Read[F ~float64]() F { return F(t.c) }

type Reader interface {
	Read() float64
}

func main() {
	var r Reader = Thermometer{21.5}
	fmt.Println(r.Read())
}
