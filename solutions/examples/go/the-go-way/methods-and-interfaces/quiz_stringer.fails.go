package main

import "fmt"

type Celsius float64

func (c *Celsius) String() string { return fmt.Sprintf("%.1f°C", float64(*c)) }

func main() {
	var s fmt.Stringer = Celsius(21)
	fmt.Println(s)
}
