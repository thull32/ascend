package main

import (
	"fmt"
	"net/http"
	"net/http/httptest"
)

// withRequestID gives every request an id and echoes it on the response.
func withRequestID(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		id := r.Header.Get("X-Request-Id")
		if id == "" {
			id = "generated-1"
		}
		next.ServeHTTP(w, r)
		w.Header().Set("X-Request-Id", id)
	})
}

func main() {
	h := withRequestID(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusNotFound)
		fmt.Fprintln(w, `{"error":{"code":"not_found","message":"job not found"}}`)
	}))
	srv := httptest.NewServer(h)
	defer srv.Close()
	resp, err := http.Get(srv.URL + "/v1/jobs/42")
	if err != nil {
		fmt.Println(err)
		return
	}
	defer resp.Body.Close()
	fmt.Printf("%d %q\n", resp.StatusCode, resp.Header.Get("X-Request-Id"))
}
