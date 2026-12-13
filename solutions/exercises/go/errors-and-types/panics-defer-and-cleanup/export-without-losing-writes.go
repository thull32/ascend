package exercise

import (
	"errors"
	"fmt"
	"io"
)

// Batch is a named set of rows to export.
type Batch struct {
	Name string
	Rows []string
}

// Opener creates the destination for one batch. Like a file on a network
// filesystem or an object-store upload, a destination may only report that
// a write failed when it is closed.
type Opener func(name string) (io.WriteCloser, error)

// ExportAll writes each batch to its own destination, one row per line, and
// stops at the first batch that fails.
func ExportAll(open Opener, batches []Batch) error {
	for _, b := range batches {
		if err := export(open, b); err != nil {
			return fmt.Errorf("export %s: %w", b.Name, err)
		}
	}
	return nil
}

// export writes one batch. Its deferred Close runs when export returns, once
// per batch, and a failed Close is joined to the error export returns.
func export(open Opener, b Batch) (err error) {
	w, err := open(b.Name)
	if err != nil {
		return err
	}
	defer func() { err = errors.Join(err, w.Close()) }()
	for _, row := range b.Rows {
		if _, err := io.WriteString(w, row+"\n"); err != nil {
			return err
		}
	}
	return nil
}
