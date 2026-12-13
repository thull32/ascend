// aux: sync.Pool against plain allocation on four goroutines, and what one oversized buffer costs a pool without a size guard
package main

import (
	"bytes"
	"flag"
	"fmt"
	"io"
	"runtime"
	"slices"
	"strconv"
	"sync"
	"testing"
)

// Event is a log event; writeEvent renders it as one line.
type Event struct {
	ID     int64
	Kind   string
	Detail string
}

var bufPool = sync.Pool{New: func() any { return new(bytes.Buffer) }}

const maxPooledBuffer = 64 << 10 // the limit fmt uses for its own buffers

func writeEvent(w io.Writer, e *Event) error {
	buf := bufPool.Get().(*bytes.Buffer)
	buf.Reset() // whatever the last user left is not ours
	buf.WriteString(strconv.FormatInt(e.ID, 10))
	buf.WriteByte(' ')
	buf.WriteString(e.Kind)
	buf.WriteByte(' ')
	buf.WriteString(e.Detail)
	buf.WriteByte('\n')
	_, err := w.Write(buf.Bytes()) // the bytes are used up before Put
	if buf.Cap() <= maxPooledBuffer {
		bufPool.Put(buf) // a buffer that grew huge is not the same shape: drop it
	}
	return err
}

// writeEventUnguarded is writeEvent without the size check, for the demo.
func writeEventUnguarded(w io.Writer, e *Event) error {
	buf := bufPool.Get().(*bytes.Buffer)
	buf.Reset()
	buf.WriteString(strconv.FormatInt(e.ID, 10))
	buf.WriteByte(' ')
	buf.WriteString(e.Kind)
	buf.WriteByte(' ')
	buf.WriteString(e.Detail)
	buf.WriteByte('\n')
	_, err := w.Write(buf.Bytes())
	bufPool.Put(buf)
	return err
}

// The benchmarks: a 64-byte struct and a 64 KiB buffer, allocated or pooled.

type small struct{ a, b, c, d, e, f, g, h int64 }

var (
	smallPool = sync.Pool{New: func() any { return new(small) }}
	bigPool   = sync.Pool{New: func() any { return new([64 << 10]byte) }}
	slicePool = sync.Pool{New: func() any { return make([]byte, 64<<10) }}
	size      = 64 << 10 // a variable, so make cannot use the stack
)

// worker is per-goroutine state on the heap; storing into it makes each
// allocation a real heap allocation, as handing it on to other code would.
type worker struct {
	s   *small
	buf []byte
	_   [64]byte // keep workers on separate cache lines
}

var (
	mu      sync.Mutex
	workers []*worker
)

func newWorker() *worker {
	w := new(worker)
	mu.Lock()
	workers = append(workers, w)
	mu.Unlock()
	return w
}

func heapInUseMiB() uint64 {
	runtime.GC()
	var m runtime.MemStats
	runtime.ReadMemStats(&m)
	return m.HeapInuse >> 20
}

func main() {
	testing.Init()
	flag.Set("test.benchtime", "300ms")
	runtime.GOMAXPROCS(4) // RunParallel runs one goroutine per P: four
	for _, c := range []struct {
		name string
		f    func(*testing.B)
	}{
		{"64B/new", func(b *testing.B) {
			b.RunParallel(func(pb *testing.PB) {
				w := newWorker()
				for pb.Next() {
					w.s = &small{a: 1}
				}
			})
		}},
		{"64B/pool", func(b *testing.B) {
			b.RunParallel(func(pb *testing.PB) {
				w := newWorker()
				for pb.Next() {
					s := smallPool.Get().(*small)
					*s = small{a: 1}
					w.s = s
					smallPool.Put(s)
				}
			})
		}},
		{"64KiB/make", func(b *testing.B) {
			b.RunParallel(func(pb *testing.PB) {
				w := newWorker()
				for pb.Next() {
					w.buf = make([]byte, size)
					w.buf[size-1] = 1
				}
			})
		}},
		{"64KiB/pool", func(b *testing.B) {
			b.RunParallel(func(pb *testing.PB) {
				w := newWorker()
				for pb.Next() {
					p := bigPool.Get().(*[64 << 10]byte)
					clear(p[:]) // the same zeroed buffer make would give
					w.buf = p[:]
					w.buf[size-1] = 1
					bigPool.Put(p)
				}
			})
		}},
		{"64KiB/pool-of-slices", func(b *testing.B) {
			b.RunParallel(func(pb *testing.PB) {
				w := newWorker()
				for pb.Next() {
					p := slicePool.Get().([]byte)
					clear(p)
					w.buf = p
					w.buf[size-1] = 1
					slicePool.Put(p) // boxes the slice header: one allocation per Put
				}
			})
		}},
	} {
		var ns []float64
		var r testing.BenchmarkResult
		for range 5 { // the machine is shared: report the median of five runs
			r = testing.Benchmark(c.f)
			ns = append(ns, float64(r.T.Nanoseconds())/float64(r.N))
		}
		slices.Sort(ns)
		fmt.Printf("%-22s %8.1f ns/op %6d B/op %d allocs/op\n", c.name, ns[2], r.AllocedBytesPerOp(), r.AllocsPerOp())
	}

	// One 64 MiB event, then a thousand small ones, with and without the guard.
	// On one P: with more, the big buffer may land in another P's private
	// slot and be dropped sooner, which is luck, not design.
	runtime.GOMAXPROCS(1)
	huge := &Event{ID: 1, Kind: "export", Detail: string(bytes.Repeat([]byte("x"), 64<<20))}
	for _, g := range []bool{false, true} {
		write := writeEventUnguarded
		if g {
			write = writeEvent
		}
		bufPool = sync.Pool{New: func() any { return new(bytes.Buffer) }}
		before := heapInUseMiB()
		write(io.Discard, huge)
		for i := range 1000 {
			write(io.Discard, &Event{ID: int64(i), Kind: "login", Detail: "ok"})
		}
		fmt.Printf("guard=%-5v heap held after 1,000 small events: %d MiB\n", g, heapInUseMiB()-before)
	}
	runtime.KeepAlive(huge)
}
