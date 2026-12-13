// Command cpuserver serves a CPU-bound handler (about 3 ms of hashing per
// request), prints its GOMAXPROCS, and when it exits by itself prints its
// cgroup's CPU throttling counters. -habit sizes GOMAXPROCS the old way.
package main

import (
	"context"
	"crypto/sha256"
	"flag"
	"fmt"
	"net/http"
	"os"
	"runtime"
	"strings"
	"time"
)

// work hashes 64 KiB n times: about 30 µs per round on this machine.
func work(n int) [32]byte {
	buf := make([]byte, 64<<10)
	var sum [32]byte
	for range n {
		sum = sha256.Sum256(buf)
		buf[0] = sum[0]
	}
	return sum
}

func cpuStat() string {
	cg, err := os.ReadFile("/proc/self/cgroup")
	if err != nil {
		return "?"
	}
	path := strings.TrimSpace(strings.TrimPrefix(string(cg), "0::"))
	raw, err := os.ReadFile("/sys/fs/cgroup" + path + "/cpu.stat")
	if err != nil {
		return "?"
	}
	var keep []string
	for _, line := range strings.Split(string(raw), "\n") {
		if strings.HasPrefix(line, "nr_") || strings.HasPrefix(line, "throttled_usec") {
			keep = append(keep, line)
		}
	}
	return strings.Join(keep, " ")
}

func main() {
	addr := flag.String("addr", "127.0.0.1:47123", "listen address")
	life := flag.Duration("for", 10*time.Second, "exit after this long")
	rounds := flag.Int("rounds", 100, "hash rounds per request")
	habit := flag.Bool("habit", false, "set GOMAXPROCS from runtime.NumCPU")
	flag.Parse()
	if *habit {
		// "Use every core": the line that sizes a Python worker pool from
		// os.cpu_count(), carried over. NumCPU counts the node's CPUs, not
		// the container's quota, and setting GOMAXPROCS by hand switches
		// off the runtime's own container-aware default.
		runtime.GOMAXPROCS(runtime.NumCPU())
	}
	http.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		sum := work(*rounds)
		fmt.Fprintf(w, "%x\n", sum[:4])
	})
	srv := &http.Server{Addr: *addr}
	ctx, cancel := context.WithTimeout(context.Background(), *life)
	defer cancel()
	go func() {
		<-ctx.Done()
		srv.Shutdown(context.Background())
	}()
	fmt.Printf("server: NumCPU=%d GOMAXPROCS=%d\n", runtime.NumCPU(), runtime.GOMAXPROCS(0))
	if err := srv.ListenAndServe(); err != http.ErrServerClosed {
		fmt.Println(err)
	}
	fmt.Println("server cpu.stat:", cpuStat())
}
