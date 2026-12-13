package main

import (
	"fmt"
	"time"
)

type UserID int64

type OrderID int64

// Refund refunds an order on behalf of the user who asked for it.
func Refund(order OrderID, requestedBy UserID) {
	fmt.Println("refunding order", order, "for user", requestedBy)
}

func main() {
	Refund(7, 42) // untyped constants convert silently: order 7, user 42

	user := UserID(7)
	Refund(OrderID(user), 42) // an explicit conversion is always allowed

	time.Sleep(5) // an untyped 5 becomes 5ns, not 5s
}
