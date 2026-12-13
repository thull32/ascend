// Command quiz_flush flushes through a ResponseWriter wrapper.
package main

import (
	"fmt"
	"net/http"
	"net/http/httptest"
)

type recorder struct {
	http.ResponseWriter
	status int
}

func (r *recorder) WriteHeader(code int) {
	r.status = code
	r.ResponseWriter.WriteHeader(code)
}

func main() {
	var w http.ResponseWriter = &recorder{ResponseWriter: httptest.NewRecorder()}
	fmt.Fprint(w, "data: 1\n\n")
	err := http.NewResponseController(w).Flush()
	fmt.Println(err)
}
