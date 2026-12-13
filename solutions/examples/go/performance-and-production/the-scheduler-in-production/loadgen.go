// aux: a closed-loop load generator: c concurrent clients send n requests in total and print latency percentiles
package main

import (
	"flag"
	"fmt"
	"io"
	"net/http"
	"slices"
	"sync"
	"time"
)

func main() {
	url := flag.String("url", "http://127.0.0.1:47123/", "target")
	c := flag.Int("c", 8, "concurrent clients")
	n := flag.Int("n", 2000, "requests in total")
	flag.Parse()
	client := &http.Client{Transport: &http.Transport{MaxIdleConnsPerHost: *c}, Timeout: 5 * time.Second}
	for start := time.Now(); ; time.Sleep(20 * time.Millisecond) { // wait for the server
		if resp, err := client.Get(*url); err == nil {
			io.Copy(io.Discard, resp.Body)
			resp.Body.Close()
			break
		}
		if time.Since(start) > 5*time.Second {
			fmt.Println("server never came up")
			return
		}
	}
	lat := make([]time.Duration, *n)
	var wg sync.WaitGroup
	next := make(chan int)
	go func() {
		for i := range *n {
			next <- i
		}
		close(next)
	}()
	begin := time.Now()
	for range *c {
		wg.Go(func() {
			for i := range next {
				t := time.Now()
				resp, err := client.Get(*url)
				if err == nil {
					io.Copy(io.Discard, resp.Body)
					resp.Body.Close()
				}
				lat[i] = time.Since(t)
			}
		})
	}
	wg.Wait()
	wall := time.Since(begin)
	slices.Sort(lat)
	q := func(p float64) time.Duration { return lat[int(p*float64(len(lat)-1))].Round(100 * time.Microsecond) }
	fmt.Printf("client: %d requests, %d at a time: %.0f req/s  p50=%v p90=%v p99=%v max=%v\n",
		*n, *c, float64(*n)/wall.Seconds(), q(0.5), q(0.9), q(0.99), lat[len(lat)-1].Round(100*time.Microsecond))
}
