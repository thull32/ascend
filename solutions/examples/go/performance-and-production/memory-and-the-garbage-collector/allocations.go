// aux: benchmarks every before-and-after pair in the allocation section (-benchmem numbers)
package main

import (
	"bytes"
	"flag"
	"fmt"
	"io"
	"slices"
	"strconv"
	"strings"
	"testing"
	"unsafe"
)

type Order struct {
	ID       int
	Customer string
	Total    int
}

// KeysSprintf is the habit: fmt for formatting, append to a nil slice.
func KeysSprintf(tenant string, orders []Order) []string {
	var keys []string
	for _, o := range orders {
		keys = append(keys, fmt.Sprintf("%s/%d", tenant, o.ID))
	}
	return keys
}

// Keys sizes the result once and builds each key in a stack buffer:
// one allocation per key, for the string itself, plus one for the slice.
func Keys(tenant string, orders []Order) []string {
	keys := make([]string, 0, len(orders))
	for _, o := range orders {
		buf := make([]byte, 0, 64)
		buf = append(buf, tenant...)
		buf = append(buf, '/')
		buf = strconv.AppendInt(buf, int64(o.ID), 10)
		keys = append(keys, string(buf))
	}
	return keys
}

func IndexGrow(orders []Order) map[int]*Order {
	idx := map[int]*Order{}
	for i := range orders {
		idx[orders[i].ID] = &orders[i]
	}
	return idx
}

func IndexSized(orders []Order) map[int]*Order {
	idx := make(map[int]*Order, len(orders))
	for i := range orders {
		idx[orders[i].ID] = &orders[i]
	}
	return idx
}

func ConcatLines(lines []string) string {
	s := ""
	for _, l := range lines {
		s += l + "\n"
	}
	return s
}

func BuildLines(lines []string) string {
	n := 0
	for _, l := range lines {
		n += len(l) + 1
	}
	var b strings.Builder
	b.Grow(n)
	for _, l := range lines {
		b.WriteString(l)
		b.WriteByte('\n')
	}
	return b.String()
}

func WriteConverted(w io.Writer, lines []string) {
	for _, l := range lines {
		w.Write([]byte(l + "\n"))
	}
}

func WriteStrings(w io.Writer, lines []string) {
	for _, l := range lines {
		io.WriteString(w, l)
		io.WriteString(w, "\n")
	}
}

type Item struct {
	SKU   int64
	Qty   int32
	Price int64
}

//go:noinline
func parseItem(i int) *Item { return &Item{SKU: int64(i), Qty: 1, Price: 100} }

//go:noinline
func parseItemValue(i int) Item { return Item{SKU: int64(i), Qty: 1, Price: 100} }

func ItemsByPointer(n int) []*Item {
	out := make([]*Item, 0, n)
	for i := range n {
		out = append(out, parseItem(i))
	}
	return out
}

func ItemsByValue(n int) []Item {
	out := make([]Item, 0, n)
	for i := range n {
		out = append(out, parseItemValue(i))
	}
	return out
}

type Padded struct {
	Active  bool
	ID      int64
	Deleted bool
	Score   int64
	Flag    bool
}

type Packed struct {
	ID      int64
	Score   int64
	Active  bool
	Deleted bool
	Flag    bool
}

var (
	sinkS   []string
	sinkStr string
	sinkM   map[int]*Order
	sinkP   []*Item
	sinkV   []Item
	sinkPad []Padded
	sinkPak []Packed
)

func main() {
	testing.Init()
	flag.Set("test.benchtime", "300ms")
	orders := make([]Order, 1000)
	for i := range orders {
		orders[i] = Order{ID: 100000 + i, Customer: "c", Total: i}
	}
	lines := make([]string, 100)
	for i := range lines {
		lines[i] = strings.Repeat("x", 40)
	}
	var buf bytes.Buffer
	fmt.Printf("sizeof Padded=%d Packed=%d\n", unsafe.Sizeof(Padded{}), unsafe.Sizeof(Packed{}))
	bench := []struct {
		name string
		f    func(b *testing.B)
	}{
		{"KeysSprintf/1000", func(b *testing.B) {
			for b.Loop() {
				sinkS = KeysSprintf("acme", orders)
			}
		}},
		{"Keys/1000", func(b *testing.B) {
			for b.Loop() {
				sinkS = Keys("acme", orders)
			}
		}},
		{"IndexGrow/1000", func(b *testing.B) {
			for b.Loop() {
				sinkM = IndexGrow(orders)
			}
		}},
		{"IndexSized/1000", func(b *testing.B) {
			for b.Loop() {
				sinkM = IndexSized(orders)
			}
		}},
		{"ConcatLines/100", func(b *testing.B) {
			for b.Loop() {
				sinkStr = ConcatLines(lines)
			}
		}},
		{"BuildLines/100", func(b *testing.B) {
			for b.Loop() {
				sinkStr = BuildLines(lines)
			}
		}},
		{"WriteConverted/100", func(b *testing.B) {
			for b.Loop() {
				buf.Reset()
				WriteConverted(&buf, lines)
			}
		}},
		{"WriteStrings/100", func(b *testing.B) {
			for b.Loop() {
				buf.Reset()
				WriteStrings(&buf, lines)
			}
		}},
		{"ItemsByPointer/1000", func(b *testing.B) {
			for b.Loop() {
				sinkP = ItemsByPointer(1000)
			}
		}},
		{"ItemsByValue/1000", func(b *testing.B) {
			for b.Loop() {
				sinkV = ItemsByValue(1000)
			}
		}},
		{"Padded/1000", func(b *testing.B) {
			for b.Loop() {
				sinkPad = make([]Padded, 1000)
			}
		}},
		{"Packed/1000", func(b *testing.B) {
			for b.Loop() {
				sinkPak = make([]Packed, 1000)
			}
		}},
	}
	for _, bm := range bench {
		var ns []float64
		var r testing.BenchmarkResult
		for range 5 { // the machine is shared: report the median of five runs
			r = testing.Benchmark(bm.f)
			ns = append(ns, float64(r.T.Nanoseconds())/float64(r.N))
		}
		slices.Sort(ns)
		fmt.Printf("%-22s %10.0f ns/op %8d B/op %6d allocs/op\n", bm.name, ns[2], r.AllocedBytesPerOp(), r.AllocsPerOp())
	}
}
