// Command habit is the service as a first-month port writes it: it finds its
// files and its version in the environment it was started in.
package main

import (
	"log"
	"net/http"
	"os"
)

func main() {
	version := os.Getenv("APP_VERSION")           // the deploy script sets it, usually
	page, err := os.ReadFile("static/index.html") // relative to the working directory
	if err != nil {
		log.Fatal(err)
	}
	http.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) { w.Write(page) })
	http.HandleFunc("/version", func(w http.ResponseWriter, r *http.Request) { w.Write([]byte(version)) })
	log.Fatal(http.ListenAndServe(":8080", nil))
}
