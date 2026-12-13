package main

type UserID int64

type OrderID int64

func Cancel(id OrderID) {}

func main() {
	var u UserID = 7
	n := int64(42)
	Cancel(42)         // A
	Cancel(OrderID(u)) // B
	Cancel(n)          // C
	Cancel(u)          // D
}
