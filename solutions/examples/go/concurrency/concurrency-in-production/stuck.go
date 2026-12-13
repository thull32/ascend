// Command stuck is a service that stops responding: a price cache refreshes
// itself while holding its lock, through a client with no timeout, from a
// dependency that accepts the connection and never answers. It serves
// /price and the pprof endpoints on 127.0.0.1:47614 and sends itself 50
// requests; read its goroutine dump to find out why none of them finish.
package main

import (
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	_ "net/http/pprof" // registers /debug/pprof/ on http.DefaultServeMux
	"sync"
	"time"
)

type PriceCache struct {
	url string

	mu      sync.Mutex
	prices  string    // guarded by mu
	fetched time.Time // guarded by mu
}

// Get returns the cached prices, refreshing them first when they are more
// than a minute old.
func (c *PriceCache) Get() (string, error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if time.Since(c.fetched) < time.Minute {
		return c.prices, nil
	}
	resp, err := http.Get(c.url) // http.DefaultClient: no timeout, under the lock
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	b, err := io.ReadAll(resp.Body)
	if err != nil {
		return "", err
	}
	c.prices, c.fetched = string(b), time.Now()
	return c.prices, nil
}

// blackHole accepts connections and never answers.
func blackHole() string {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		log.Fatal(err)
	}
	go func() {
		var held []net.Conn
		for {
			c, err := ln.Accept()
			if err != nil {
				return
			}
			held = append(held, c)
		}
	}()
	return "http://" + ln.Addr().String() + "/prices"
}

func main() {
	cache := &PriceCache{url: blackHole()}
	http.HandleFunc("GET /price", func(w http.ResponseWriter, r *http.Request) {
		p, err := cache.Get()
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadGateway)
			return
		}
		fmt.Fprintln(w, p)
	})
	go func() {
		time.Sleep(100 * time.Millisecond)
		client := &http.Client{Timeout: time.Second} // the callers give up; the handlers do not
		for range 50 {
			go client.Get("http://127.0.0.1:47614/price")
		}
	}()
	log.Fatal(http.ListenAndServe("127.0.0.1:47614", nil))
}
