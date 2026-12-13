// Command escape shows three values that escape to the heap and the rewrite
// that keeps each on the stack. Build it with -gcflags=-m to see the
// compiler's decisions; run it to count the allocations.
package main

import (
	"cmp"
	"fmt"
	"io"
	"slices"
	"sort"
	"strconv"
	"testing"
)

type Order struct {
	ID    int
	Total int
}

// 1. fmt takes ...any: every argument is boxed into an interface.

func cacheKey(tenant string, id int) string {
	return fmt.Sprintf("%s/%d", tenant, id)
}

func cacheKeyAppend(tenant string, id int) string {
	buf := make([]byte, 0, 64)
	buf = append(buf, tenant...)
	buf = append(buf, '/')
	buf = strconv.AppendInt(buf, int64(id), 10)
	return string(buf)
}

// 2. sort.Slice takes the slice as an any.

func sortByTotal(orders []Order) {
	sort.Slice(orders, func(i, j int) bool { return orders[i].Total < orders[j].Total })
}

func sortByTotalGeneric(orders []Order) {
	slices.SortFunc(orders, func(a, b Order) int { return cmp.Compare(a.Total, b.Total) })
}

// 3. A buffer handed to an interface method: the compiler cannot see the callee.

func writeStatus(w io.Writer, code int) error {
	buf := make([]byte, 0, 16)
	buf = strconv.AppendInt(buf, int64(code), 10)
	_, err := w.Write(buf)
	return err
}

type statusWriter struct {
	w       io.Writer
	scratch [16]byte // lives as long as the writer: allocated once, reused
}

func (s *statusWriter) writeStatus(code int) error {
	_, err := s.w.Write(strconv.AppendInt(s.scratch[:0], int64(code), 10))
	return err
}

func main() {
	orders := []Order{{1, 30}, {2, 10}, {3, 20}}
	sw := &statusWriter{w: io.Discard}
	var s string
	tenant, id := string([]byte("acme")), 104233 // not constants, as in a real request
	for _, c := range []struct {
		name string
		f    func()
	}{
		{"cacheKey", func() { id++; s = cacheKey(tenant, id) }},
		{"cacheKeyAppend", func() { id++; s = cacheKeyAppend(tenant, id) }},
		{"sortByTotal", func() { sortByTotal(orders) }},
		{"sortByTotalGeneric", func() { sortByTotalGeneric(orders) }},
		{"writeStatus", func() { writeStatus(io.Discard, id) }},
		{"statusWriter.writeStatus", func() { sw.writeStatus(id) }},
	} {
		fmt.Printf("%-26s %.0f allocations\n", c.name, testing.AllocsPerRun(1000, c.f))
	}
	_ = s
}
