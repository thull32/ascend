package main

import (
	"fmt"
	"net/http"
	"net/http/httptest"
)

// statusRecorder remembers the status code a handler wrote. Embedding the
// interface promotes Header, Write and WriteHeader; it overrides one of them.
type statusRecorder struct {
	http.ResponseWriter
	status int
}

func (r *statusRecorder) WriteHeader(code int) {
	r.status = code
	r.ResponseWriter.WriteHeader(code)
}

// unwrappingRecorder is the same wrapper plus Unwrap, which lets
// http.ResponseController find the methods the wrapper hides.
type unwrappingRecorder struct {
	statusRecorder
}

func (r *unwrappingRecorder) Unwrap() http.ResponseWriter {
	return r.ResponseWriter
}

func main() {
	var w http.ResponseWriter = httptest.NewRecorder()
	_, ok := w.(http.Flusher)
	fmt.Println("original is a Flusher:", ok)

	wrapped := &statusRecorder{ResponseWriter: w}
	_, ok = http.ResponseWriter(wrapped).(http.Flusher)
	fmt.Println("wrapped is a Flusher: ", ok)
	fmt.Println("Flush via controller: ", http.NewResponseController(wrapped).Flush())

	unwrapping := &unwrappingRecorder{statusRecorder{ResponseWriter: w}}
	fmt.Println("with Unwrap:          ", http.NewResponseController(unwrapping).Flush())
}
