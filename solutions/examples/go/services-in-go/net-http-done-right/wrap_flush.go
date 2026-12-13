// aux: prints whether a streaming handler can flush through each kind of ResponseWriter wrapper; the lesson shows its output
// Command wrap_flush shows what a ResponseWriter wrapper hides: a streaming
// handler that asserts http.Flusher, and one that uses http.ResponseController,
// each behind a wrapper with and without an Unwrap method.
package main

import (
	"fmt"
	"net/http"
	"net/http/httptest"
)

// plainRecorder is the wrapper most first middleware writes: it embeds the
// interface, so only the interface's three methods are promoted.
type plainRecorder struct {
	http.ResponseWriter
	status int
}

func (r *plainRecorder) WriteHeader(code int) { r.status = code; r.ResponseWriter.WriteHeader(code) }

// unwrapRecorder is the same wrapper with the one method Go 1.20 asks for.
type unwrapRecorder struct {
	http.ResponseWriter
	status int
}

func (r *unwrapRecorder) WriteHeader(code int) { r.status = code; r.ResponseWriter.WriteHeader(code) }

func (r *unwrapRecorder) Unwrap() http.ResponseWriter { return r.ResponseWriter }

func assertFlusher(w http.ResponseWriter, r *http.Request) {
	fmt.Fprint(w, "event: tick\n\n")
	f, ok := w.(http.Flusher)
	if !ok {
		fmt.Println("    w.(http.Flusher): not a Flusher, nothing flushed")
		return
	}
	f.Flush()
	fmt.Println("    w.(http.Flusher): flushed")
}

func useController(w http.ResponseWriter, r *http.Request) {
	fmt.Fprint(w, "event: tick\n\n")
	if err := http.NewResponseController(w).Flush(); err != nil {
		fmt.Println("    ResponseController.Flush:", err)
		return
	}
	fmt.Println("    ResponseController.Flush: flushed")
}

func main() {
	wrappers := []struct {
		name string
		wrap func(http.ResponseWriter) http.ResponseWriter
	}{
		{"no wrapper", func(w http.ResponseWriter) http.ResponseWriter { return w }},
		{"wrapper without Unwrap", func(w http.ResponseWriter) http.ResponseWriter { return &plainRecorder{ResponseWriter: w} }},
		{"wrapper with Unwrap", func(w http.ResponseWriter) http.ResponseWriter { return &unwrapRecorder{ResponseWriter: w} }},
	}
	for _, wr := range wrappers {
		fmt.Println(wr.name + ":")
		for _, h := range []http.HandlerFunc{assertFlusher, useController} {
			h(wr.wrap(httptest.NewRecorder()), httptest.NewRequest("GET", "/events", nil))
		}
	}
}
