// Command http_panic shows what net/http does with a handler that panics, and
// the same handler behind a recovering middleware. It listens on the address
// given as its argument (127.0.0.1 and a free port) and stops after two requests.
package main

import (
	"fmt"
	"io"
	"log"
	"log/slog"
	"net"
	"net/http"
	"os"
	"runtime/debug"
	"strings"
)

func prices(w http.ResponseWriter, r *http.Request) {
	var cache map[string]int // bug: never initialised
	cache[r.URL.Query().Get("sku")] = 12
	fmt.Fprintln(w, "ok")
}

// recoverer is the boundary: a panic in one request becomes a 500 and one log
// record for that request. http.ErrAbortHandler is net/http's own signal, so
// it is passed on.
func recoverer(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		defer func() {
			p := recover()
			if p == nil {
				return
			}
			if p == http.ErrAbortHandler {
				panic(p)
			}
			slog.Error("handler panicked", "method", r.Method, "path", r.URL.Path,
				"panic", p, "stack", string(debug.Stack()))
			http.Error(w, "internal error", http.StatusInternalServerError)
		}()
		next.ServeHTTP(w, r)
	})
}

func main() {
	ln, err := net.Listen("tcp", os.Args[1])
	if err != nil {
		log.Fatal(err)
	}
	mux := http.NewServeMux()
	mux.HandleFunc("/raw/prices", prices)
	mux.Handle("/safe/prices", recoverer(http.HandlerFunc(prices)))
	srv := &http.Server{Handler: mux, ErrorLog: log.New(os.Stdout, "server log: ", 0)}
	slog.SetDefault(slog.New(slog.NewTextHandler(os.Stdout, &slog.HandlerOptions{
		ReplaceAttr: func(groups []string, a slog.Attr) slog.Attr {
			if a.Key == slog.TimeKey || a.Key == "stack" {
				return slog.Attr{} // keep the transcript short
			}
			return a
		},
	})))
	go srv.Serve(ln)
	defer srv.Close()

	for _, path := range []string{"/raw/prices?sku=mug", "/safe/prices?sku=mug"} {
		resp, err := http.Get("http://" + os.Args[1] + path)
		if err != nil {
			fmt.Println("client:", err)
			continue
		}
		body, _ := io.ReadAll(resp.Body)
		resp.Body.Close()
		fmt.Println("client:", resp.Status, strings.TrimSpace(string(body)))
	}
}
