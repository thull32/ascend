// aux: counts the goroutines NumGoroutine and the goroutineleak profile see per leak shape; the lesson shows its numbers
// Command leak_shapes produces each of the lesson's six leak shapes 100 times and reports how many
// goroutines runtime.NumGoroutine and Go 1.27's goroutineleak profile each see. Pass a shape's first
// word to run only that one, and "dump" as a second argument to print the goroutine profile.
package main

import (
	"bytes"
	"errors"
	"fmt"
	"net"
	"os"
	"runtime"
	"runtime/pprof"
	"strings"
	"time"
)

const n = 100

// 1. A send with no receiver: the caller returned before reading.
func sendNoReceiver() {
	ch := make(chan int)
	go func() { ch <- 1 }()
}

// 2. A receive on a channel nobody sends on or closes.
func recvNobodyCloses() {
	reply := make(chan string)
	go func() {
		if r := <-reply; r != "" {
			fmt.Println(r)
		}
	}()
}

// 3. A range over a channel the producer never closes.
func rangeNeverClosed() {
	ch := make(chan int)
	go func() {
		for v := range ch {
			_ = v
		}
	}()
	ch <- 1
	ch <- 2
	// forgot close(ch)
}

// 4. A ticker loop with no exit.
func tickerLoop() {
	go func() {
		for range time.Tick(5 * time.Millisecond) {
		}
	}()
}

// 5. A read on a connection with no deadline, from a peer that never writes.
func ioNoDeadline(addr string) {
	c, err := net.Dial("tcp", addr)
	if err != nil {
		panic(err)
	}
	go func() {
		buf := make([]byte, 1)
		c.Read(buf)
	}()
}

// 6. Workers abandoned on the early-return path.
func abandonedWorkers() error {
	results := make(chan error)
	for i := range 4 {
		go func() {
			if i > 0 {
				time.Sleep(time.Millisecond)
			}
			results <- check(i)
		}()
	}
	for range 4 {
		if err := <-results; err != nil {
			return err // the three later senders block forever
		}
	}
	return nil
}

func check(i int) error {
	if i == 0 {
		return errors.New("invalid")
	}
	return nil
}

func leakProfileCount() int {
	var b bytes.Buffer
	pprof.Lookup("goroutineleak").WriteTo(&b, 1)
	line, _, _ := strings.Cut(b.String(), "\n")
	var total int
	fmt.Sscanf(line, "goroutineleak profile: total %d", &total)
	return total
}

func main() {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		panic(err)
	}
	var held []net.Conn
	go func() {
		for {
			c, err := ln.Accept()
			if err != nil {
				return
			}
			held = append(held, c) // accept and never write
		}
	}()
	shapes := []struct {
		name string
		f    func()
	}{
		{"send, no receiver", sendNoReceiver},
		{"receive, nobody sends or closes", recvNobodyCloses},
		{"range over a channel never closed", rangeNeverClosed},
		{"ticker loop with no exit", tickerLoop},
		{"read with no deadline", func() { ioNoDeadline(ln.Addr().String()) }},
		{"workers abandoned on early return", func() { abandonedWorkers() }},
	}
	for _, s := range shapes {
		if len(os.Args) > 1 && !strings.HasPrefix(s.name, os.Args[1]) {
			continue
		}
		before := runtime.NumGoroutine()
		baseLeak := leakProfileCount()
		for range n {
			s.f()
		}
		time.Sleep(50 * time.Millisecond)
		if len(os.Args) > 2 && os.Args[2] == "dump" {
			pprof.Lookup("goroutine").WriteTo(os.Stdout, 2)
		}
		fmt.Printf("%-36s NumGoroutine +%d, goroutineleak profile +%d\n",
			s.name, runtime.NumGoroutine()-before, leakProfileCount()-baseLeak)
	}
}
