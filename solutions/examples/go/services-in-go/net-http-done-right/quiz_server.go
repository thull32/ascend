// Command quiz_server is the review question's service: a route with a
// TimeoutHandler on a server built by ListenAndServe.
package main

import (
	"io"
	"log"
	"net/http"
	"time"
)

func upload() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		n, err := io.Copy(io.Discard, r.Body)
		if err != nil {
			http.Error(w, "bad upload", http.StatusBadRequest)
			return
		}
		log.Printf("received %d bytes", n)
		w.WriteHeader(http.StatusNoContent)
	})
}

func main() {
	mux := http.NewServeMux()
	mux.Handle("POST /upload", http.TimeoutHandler(upload(), 30*time.Second, "timed out"))
	log.Fatal(http.ListenAndServe(":8080", mux))
}
