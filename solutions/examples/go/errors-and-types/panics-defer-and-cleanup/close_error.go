// Command close_error shows a write path whose failure only Close reports:
// gzip buffers the compressed data and writes it, with its trailer, on Close.
package main

import (
	"compress/gzip"
	"errors"
	"fmt"
	"io"
	"syscall"
)

// disk accepts limit bytes, then fails as a full disk does.
type disk struct {
	written, limit int
}

func (d *disk) Write(p []byte) (int, error) {
	if d.written+len(p) > d.limit {
		return 0, syscall.ENOSPC
	}
	d.written += len(p)
	return len(p), nil
}

func writeReport(w io.Writer, rows []string) error {
	zw := gzip.NewWriter(w)
	defer zw.Close() // the error that matters is dropped here
	for _, r := range rows {
		if _, err := io.WriteString(zw, r+"\n"); err != nil {
			return err
		}
	}
	return nil
}

func writeReportChecked(w io.Writer, rows []string) (err error) {
	zw := gzip.NewWriter(w)
	defer func() { err = errors.Join(err, zw.Close()) }()
	for _, r := range rows {
		if _, err := io.WriteString(zw, r+"\n"); err != nil {
			return err
		}
	}
	return nil
}

func main() {
	rows := []string{"sku,qty", "mug,2", "lamp,1"}
	d := &disk{limit: 16}
	fmt.Printf("writeReport:        err=%v, %d bytes on disk\n", writeReport(d, rows), d.written)
	d = &disk{limit: 16}
	err := writeReportChecked(d, rows)
	fmt.Printf("writeReportChecked: err=%v, %d bytes on disk\n", err, d.written)
	fmt.Println(errors.Is(err, syscall.ENOSPC))
}
