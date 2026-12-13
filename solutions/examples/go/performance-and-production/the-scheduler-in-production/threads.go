// aux: 500 goroutines that each block for 200 ms, in time.Sleep, in a blocking system call, or in a system call behind a 16-slot semaphore, and the OS threads each way needs
package main

import (
	"flag"
	"fmt"
	"runtime/debug"
	"runtime/metrics"
	"sync"
	"syscall"
	"time"
)

func threads() uint64 {
	s := []metrics.Sample{{Name: "/sched/threads/total:threads"}}
	metrics.Read(s)
	return s[0].Value.Uint64()
}

// blockingCall stands in for a system call the netpoller cannot help with:
// a read from a slow disk, a cgo call into a C library. It holds its thread.
func blockingCall() {
	ts := syscall.NsecToTimespec((200 * time.Millisecond).Nanoseconds())
	syscall.Nanosleep(&ts, nil)
}

func main() {
	mode := flag.String("mode", "sleep", "sleep, syscall or bounded")
	maxThreads := flag.Int("max-threads", 0, "debug.SetMaxThreads, if set")
	flag.Parse()
	if *maxThreads > 0 {
		debug.SetMaxThreads(*maxThreads)
	}
	sem := make(chan struct{}, 16)
	var peak uint64
	var wg sync.WaitGroup
	start := time.Now()
	for range 500 {
		wg.Go(func() {
			switch *mode {
			case "sleep":
				time.Sleep(200 * time.Millisecond) // parks the goroutine; the thread runs others
			case "syscall":
				blockingCall()
			case "bounded":
				sem <- struct{}{}
				blockingCall()
				<-sem
			}
		})
	}
	done := make(chan struct{})
	go func() { wg.Wait(); close(done) }()
	for t := time.NewTicker(10 * time.Millisecond); ; {
		peak = max(peak, threads())
		select {
		case <-t.C:
			continue
		case <-done:
		}
		break
	}
	fmt.Printf("%-8s 500 goroutines blocked 200 ms each: took %v, peak OS threads %d\n", *mode, time.Since(start).Round(10*time.Millisecond), peak)
}
