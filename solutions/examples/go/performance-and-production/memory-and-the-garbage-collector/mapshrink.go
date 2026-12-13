// aux: shows that deleting every key leaves a map's memory in place, and what copying it into a new map recovers
package main

import (
	"fmt"
	"runtime"
)

type session struct {
	user  [4]int64
	flags uint64
}

func heapMiB() uint64 {
	runtime.GC()
	var m runtime.MemStats
	runtime.ReadMemStats(&m)
	return m.HeapAlloc >> 20
}

func main() {
	base := heapMiB()
	sessions := make(map[int64]session)
	for i := range int64(1_000_000) {
		sessions[i] = session{flags: uint64(i)}
	}
	fmt.Printf("1,000,000 sessions:            %3d MiB\n", heapMiB()-base)
	for i := range int64(999_000) {
		delete(sessions, i)
	}
	fmt.Printf("after deleting all but 1,000:  %3d MiB (len %d)\n", heapMiB()-base, len(sessions))
	fresh := make(map[int64]session, len(sessions))
	for k, v := range sessions {
		fresh[k] = v
	}
	sessions = fresh
	fmt.Printf("after copying into a new map:  %3d MiB (len %d)\n", heapMiB()-base, len(sessions))
	runtime.KeepAlive(sessions)
}
