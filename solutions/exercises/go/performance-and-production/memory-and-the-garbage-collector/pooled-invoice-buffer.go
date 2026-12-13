package exercise

import (
	"bytes"
	"strconv"
	"sync"
)

// Line is one row of an invoice.
type Line struct {
	SKU   string
	Qty   int
	Cents int64
}

// bufPool saves allocating a fresh buffer for every invoice.
var bufPool = sync.Pool{New: func() any { return new(bytes.Buffer) }}

// maxPooled is the largest buffer worth keeping: one huge invoice must not
// pin its buffer for every small invoice after it (fmt uses the same limit).
const maxPooled = 64 << 10

// RenderCSV renders an invoice as CSV, one "sku,qty,cents" row per line.
func RenderCSV(lines []Line) []byte {
	buf := bufPool.Get().(*bytes.Buffer)
	buf.Reset()
	for _, l := range lines {
		buf.WriteString(l.SKU)
		buf.WriteByte(',')
		buf.WriteString(strconv.Itoa(l.Qty))
		buf.WriteByte(',')
		buf.WriteString(strconv.FormatInt(l.Cents, 10))
		buf.WriteByte('\n')
	}
	out := bytes.Clone(buf.Bytes()) // the caller's copy: buf goes back to the pool
	if buf.Cap() <= maxPooled {
		bufPool.Put(buf)
	}
	return out
}
