// aux: measures the heap a 16-byte sub-slice keeps alive, with and without a copy; the lesson shows its numbers
// Command retention reads 50 "files" of 1 MiB each and keeps a 16-byte
// prefix of each (a checksum, say), first as a sub-slice and then as a
// clone, and reports the live heap after a forced collection.
package main

import (
	"bytes"
	"fmt"
	"runtime"
	"slices"
)

func readFile() []byte { return bytes.Repeat([]byte{'x'}, 1<<20) }

func liveMiB() float64 {
	runtime.GC()
	var m runtime.MemStats
	runtime.ReadMemStats(&m)
	return float64(m.HeapAlloc) / (1 << 20)
}

func main() {
	base := liveMiB()

	var views [][]byte
	for range 50 {
		views = append(views, readFile()[:16]) // shares the 1 MiB array
	}
	fmt.Printf("50 sub-slices: %.1f MiB live\n", liveMiB()-base)
	runtime.KeepAlive(views)
	views = nil

	base = liveMiB()
	var copies [][]byte
	for range 50 {
		copies = append(copies, slices.Clone(readFile()[:16])) // 16 bytes of its own
	}
	fmt.Printf("50 clones:     %.1f MiB live\n", liveMiB()-base)
	runtime.KeepAlive(copies)
}
