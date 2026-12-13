package main

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	_ "net/http/pprof" // imported by a debugging helper, three packages away
)

func main() {
	// The public API registers its routes on the default mux and serves it.
	http.HandleFunc("GET /orders", func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprintln(w, "[]")
	})
	for _, path := range []string{"/orders", "/debug/pprof/cmdline", "/debug/pprof/goroutine?debug=1"} {
		rec := httptest.NewRecorder()
		http.DefaultServeMux.ServeHTTP(rec, httptest.NewRequest("GET", path, nil))
		fmt.Println(rec.Code, path)
	}
}
