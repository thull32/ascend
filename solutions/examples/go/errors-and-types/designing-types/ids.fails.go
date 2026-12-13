package main

import "fmt"

type UserID int64

type OrderID int64

// Refund refunds an order on behalf of the user who asked for it.
func Refund(order OrderID, requestedBy UserID) {
	fmt.Println("refunding order", order, "for user", requestedBy)
}

func main() {
	user, order := UserID(7), OrderID(42)
	Refund(user, order)
}
