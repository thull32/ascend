// Command cachewarm fills a 44 MiB cache while serving requests that each
// allocate 64 KiB of short-lived buffers, printing the heap every 250 ms.
// Run it under a 64 MiB memory cgroup with and without -cgroup-limit.
package main

import (
	"bufio"
	"bytes"
	"flag"
	"fmt"
	"io"
	"os"
	"runtime/debug"
	"runtime/metrics"
	"strconv"
	"strings"
	"time"
)

// setMemoryLimitFromCgroup sets the Go memory limit to fraction of the
// cgroup v2 memory limit, unless GOMEMLIMIT is set or there is no limit.
func setMemoryLimitFromCgroup(fraction float64) (int64, error) {
	if os.Getenv("GOMEMLIMIT") != "" {
		return debug.SetMemoryLimit(-1), nil // the operator's choice wins
	}
	cg, err := os.ReadFile("/proc/self/cgroup") // "0::/path/of/the/cgroup"
	if err != nil {
		return 0, err
	}
	path := strings.TrimSpace(strings.TrimPrefix(string(cg), "0::"))
	raw, err := os.ReadFile("/sys/fs/cgroup" + path + "/memory.max")
	if err != nil {
		return 0, err
	}
	s := strings.TrimSpace(string(raw))
	if s == "max" {
		return debug.SetMemoryLimit(-1), nil // no limit to respect
	}
	limit, err := strconv.ParseInt(s, 10, 64)
	if err != nil {
		return 0, err
	}
	debug.SetMemoryLimit(int64(float64(limit) * fraction))
	return debug.SetMemoryLimit(-1), nil
}

var cache [][]byte

func rss() int64 {
	f, err := os.Open("/proc/self/status")
	if err != nil {
		return 0
	}
	defer f.Close()
	s := bufio.NewScanner(f)
	for s.Scan() {
		if v, ok := strings.CutPrefix(s.Text(), "VmRSS:"); ok {
			kb, _ := strconv.ParseInt(strings.TrimSpace(strings.TrimSuffix(v, "kB")), 10, 64)
			return kb << 10
		}
	}
	return 0
}

// handleRequest stands in for a handler: 64 KiB of buffers, garbage as soon
// as the response is written.
func handleRequest(w io.Writer) {
	for range 16 {
		buf := make([]byte, 4<<10)
		buf[0] = 1
		w.Write(buf)
	}
}

func main() {
	fromCgroup := flag.Bool("cgroup-limit", false, "set the memory limit to 90% of the cgroup's")
	flag.Parse()
	if *fromCgroup {
		if _, err := setMemoryLimitFromCgroup(0.9); err != nil {
			fmt.Fprintln(os.Stderr, "memory limit:", err)
		}
	}
	s := []metrics.Sample{{Name: "/gc/gomemlimit:bytes"}, {Name: "/gc/heap/live:bytes"}, {Name: "/gc/heap/goal:bytes"}, {Name: "/gc/cycles/total:gc-cycles"}}
	metrics.Read(s)
	fmt.Printf("GOMEMLIMIT as the runtime sees it: %d bytes\n", s[0].Value.Uint64())
	start := time.Now()
	for tick := 0; tick < 300; tick++ { // 300 ticks of 10 ms: 3 seconds
		for len(cache) < min(tick, 200)*44*16/200 {
			cache = append(cache, bytes.Repeat([]byte("x"), 64<<10)) // the cache warms to 44 MiB over 2 s
		}
		for range 50 {
			handleRequest(io.Discard)
		}
		if tick%25 == 0 {
			metrics.Read(s)
			fmt.Printf("%5dms live=%3d MiB goal=%3d MiB rss=%3d MiB gcs=%d\n", time.Since(start).Milliseconds(),
				s[1].Value.Uint64()>>20, s[2].Value.Uint64()>>20, rss()>>20, s[3].Value.Uint64())
		}
		time.Sleep(10 * time.Millisecond)
	}
	fmt.Println("finished")
}
