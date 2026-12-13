// Command quiz_conflict registers a method pattern with a wildcard and a
// method-less literal path that overlap.
package main

import (
	"fmt"
	"net/http"
)

func show(w http.ResponseWriter, r *http.Request) { fmt.Fprintln(w, "item", r.PathValue("id")) }

func form(w http.ResponseWriter, r *http.Request) { fmt.Fprintln(w, "new item form") }

func main() {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /items/{id}", show)
	mux.HandleFunc("/items/new", form)
	fmt.Println("registered")
}
