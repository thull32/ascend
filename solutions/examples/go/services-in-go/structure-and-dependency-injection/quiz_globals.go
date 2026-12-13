package main

import (
	"fmt"
	"net/http"
	"net/http/httptest"
)

var settings map[string]string

func NewServer(s map[string]string) http.Handler {
	settings = s
	mux := http.NewServeMux()
	mux.HandleFunc("GET /region", func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprint(w, settings["region"])
	})
	return mux
}

func main() {
	eu := NewServer(map[string]string{"region": "eu"})
	us := NewServer(map[string]string{"region": "us"})
	_ = us

	rec := httptest.NewRecorder()
	eu.ServeHTTP(rec, httptest.NewRequest("GET", "/region", nil))
	fmt.Println(rec.Body.String())
}
