// Command quiz_leak is the review question's error handling.
package main

import (
	"fmt"
	"net/http"
)

type Order struct{ ID string }

type Orders interface {
	Get(id string) (Order, error)
}

func getOrder(orders Orders) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		o, err := orders.Get(r.PathValue("id"))
		if err != nil {
			http.Error(w, err.Error(), http.StatusInternalServerError)
			return
		}
		fmt.Fprintln(w, o.ID)
	}
}

func main() {
	_ = getOrder
}
