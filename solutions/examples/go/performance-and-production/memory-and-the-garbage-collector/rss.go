// aux: after a 200 MiB spike, compares what the runtime reports with the RSS the kernel charges: idle for 3 s, then 3 s of light traffic
package main

import (
	"bufio"
	"fmt"
	"os"
	"runtime"
	"runtime/debug"
	"strconv"
	"strings"
	"time"
)

func rssMiB() int64 {
	f, err := os.Open("/proc/self/status")
	if err != nil {
		return 0
	}
	defer f.Close()
	s := bufio.NewScanner(f)
	for s.Scan() {
		if v, ok := strings.CutPrefix(s.Text(), "VmRSS:"); ok {
			kb, _ := strconv.ParseInt(strings.TrimSpace(strings.TrimSuffix(v, "kB")), 10, 64)
			return kb >> 10
		}
	}
	return 0
}

func report(when string) {
	var m runtime.MemStats
	runtime.ReadMemStats(&m)
	fmt.Printf("%-22s HeapAlloc=%4d HeapInuse=%4d HeapIdle=%4d HeapReleased=%4d StackInuse=%2d Sys=%4d RSS=%4d (MiB)\n",
		when, m.HeapAlloc>>20, m.HeapInuse>>20, m.HeapIdle>>20, m.HeapReleased>>20, m.StackInuse>>20, m.Sys>>20, rssMiB())
}

var keep [][]byte
var sink []byte

func main() {
	// A spike: 200 MiB of 32 KiB buffers, every eighth of which survives it.
	for i := range 6400 {
		b := make([]byte, 32<<10)
		for j := 0; j < len(b); j += 4096 {
			b[j] = 1 // touch every page, as real data would
		}
		keep = append(keep, b)
		_ = i
	}
	report("during the spike")
	for i := range keep {
		if i%8 != 0 {
			keep[i] = nil
		}
	}
	runtime.GC()
	report("after GC")
	time.Sleep(3 * time.Second)
	report("idle, 3s")
	for s := 1; s <= 3; s++ {
		for range 100 { // light traffic: 1 MiB of garbage every 10 ms
			for range 32 {
				sink = make([]byte, 32<<10)
			}
			time.Sleep(10 * time.Millisecond)
		}
		report(fmt.Sprintf("light traffic, %ds", s))
	}
	debug.FreeOSMemory()
	report("after FreeOSMemory")
}
