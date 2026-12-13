// aux: measures what zero-value http.Server and http.Client timeouts mean, with 1,000 idle clients and a server that never answers
// Command timeouts shows what the zero values of http.Server's and
// http.Client's timeout fields mean: no timeout. 1,000 clients connect and
// send nothing, to a server without ReadHeaderTimeout and to one with it;
// then a client calls a server that accepts and never answers.
package main

import (
	"fmt"
	"net"
	"net/http"
	"runtime"
	"time"
)

func serve(srv *http.Server) string {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		panic(err)
	}
	go srv.Serve(ln)
	return ln.Addr().String()
}

// idleClients opens n connections and sends nothing on them.
func idleClients(addr string, n int) []net.Conn {
	var conns []net.Conn
	for range n {
		c, err := net.Dial("tcp", addr)
		if err != nil {
			panic(err)
		}
		conns = append(conns, c)
	}
	return conns
}

func main() {
	ok := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {})

	for _, srv := range []*http.Server{
		{Handler: ok}, // every timeout zero: none
		{Handler: ok, ReadHeaderTimeout: time.Second},
	} {
		before := runtime.NumGoroutine()
		conns := idleClients(serve(srv), 1000)
		time.Sleep(500 * time.Millisecond)
		during := runtime.NumGoroutine() - before
		time.Sleep(2 * time.Second)
		fmt.Printf("ReadHeaderTimeout %v: server goroutines after 0.5s: %d, after 2.5s: %d\n",
			srv.ReadHeaderTimeout, during, runtime.NumGoroutine()-before)
		for _, c := range conns {
			c.Close()
		}
		srv.Close()
		time.Sleep(500 * time.Millisecond) // let the closed connections' goroutines exit
	}

	// A server that accepts connections and never writes a byte.
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		panic(err)
	}
	go func() {
		for {
			c, err := ln.Accept()
			if err != nil {
				return
			}
			_ = c // held open, never answered
		}
	}()
	url := "http://" + ln.Addr().String()

	client := &http.Client{Timeout: 2 * time.Second}
	start := time.Now()
	_, err = client.Get(url)
	fmt.Printf("Client{Timeout: 2s}: %v after %v\n", err, time.Since(start).Round(100*time.Millisecond))

	done := make(chan error, 1)
	go func() {
		_, err := http.Get(url) // http.DefaultClient: Timeout is zero
		done <- err
	}()
	select {
	case err := <-done:
		fmt.Println("DefaultClient returned:", err)
	case <-time.After(10 * time.Second):
		fmt.Println("DefaultClient: still waiting after 10s, and it will wait forever")
	}
}
